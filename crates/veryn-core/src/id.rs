//! Persistent identities and digests (IMPLEMENTATION_PLAN.md §7.2, spec §1.3, §3.2).
//!
//! Outputs carry only these identities (invariant I3). Runtime interner IDs, parser
//! symbol IDs, and value numbers never appear in persisted or printed output.
//!
//! Digests are BLAKE3, displayed as `b3:` plus 64 lowercase hex digits.
//! - File contents use plain BLAKE3 of the raw bytes ([`ContentDigest::of_bytes`]), the
//!   `source_bytes_blake3` field of spec §5.3. It matches `b3sum`.
//! - Every derived identity hashes the compact canonical bytes of its input
//!   ([`crate::canon::to_compact_string`]) in BLAKE3 key-derivation mode, with one context
//!   string per identity type ([`contexts`]). Equal inputs under different contexts never
//!   share a digest.

use std::fmt;
use std::str::FromStr;

use crate::canon::{CanonicalKey, ToCanonical, ValueWriter, Written, to_compact_string};

/// BLAKE3 key-derivation contexts, one per identity type (IMPLEMENTATION_PLAN.md §7.2).
/// Changing any of these changes every digest of that type.
pub mod contexts {
    /// Snapshot digest over the canonical inputs manifest.
    pub const SNAPSHOT: &str = "veryn 2026-12 snapshot v0";
    /// Policy version over the canonicalized policy document.
    pub const POLICY: &str = "veryn 2026-12 policy v0";
    /// [`super::ObligationId`].
    pub const OBLIGATION: &str = "veryn 2026-12 obligation v0";
    /// [`super::EvidenceId`].
    pub const EVIDENCE: &str = "veryn 2026-12 evidence v0";
}

/// A canonical repository-relative path: valid UTF-8, `/`-separated, relative, with no
/// empty, `.`, or `..` segment, no NUL, and no backslash. Case is preserved byte-exactly,
/// and ordering is byte-wise, so it never depends on the host filesystem.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RepoPath(String);

/// Why a string is not a [`RepoPath`]. Checks run in declaration order and the first
/// failure is reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RepoPathError {
    /// The path is empty.
    #[error("repository path is empty")]
    Empty,
    /// The bytes are not valid UTF-8.
    #[error("repository path is not valid UTF-8")]
    NonUtf8,
    /// The path contains a NUL byte.
    #[error("repository path contains a NUL byte")]
    Nul,
    /// The path contains a backslash, which is rejected for portability.
    #[error("repository path contains a backslash")]
    Backslash,
    /// The path starts with `/`.
    #[error("repository path is absolute")]
    LeadingSlash,
    /// The path has an empty segment (`a//b` or a trailing `/`).
    #[error("repository path has an empty segment")]
    EmptySegment,
    /// The path has a `.` segment.
    #[error("repository path has a '.' segment")]
    DotSegment,
    /// The path has a `..` segment.
    #[error("repository path has a '..' segment")]
    DotDotSegment,
}

impl RepoPath {
    /// Validates `path` as a canonical repository-relative path.
    pub fn new(path: &str) -> Result<Self, RepoPathError> {
        validate_repo_path(path)?;
        Ok(Self(path.to_owned()))
    }

    /// Validates raw path bytes, rejecting non-UTF-8 input.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, RepoPathError> {
        if bytes.is_empty() {
            return Err(RepoPathError::Empty);
        }
        let path = std::str::from_utf8(bytes).map_err(|_| RepoPathError::NonUtf8)?;
        Self::new(path)
    }

    /// The path text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn validate_repo_path(path: &str) -> Result<(), RepoPathError> {
    if path.is_empty() {
        return Err(RepoPathError::Empty);
    }
    if path.contains('\0') {
        return Err(RepoPathError::Nul);
    }
    if path.contains('\\') {
        return Err(RepoPathError::Backslash);
    }
    if path.starts_with('/') {
        return Err(RepoPathError::LeadingSlash);
    }
    for segment in path.split('/') {
        match segment {
            "" => return Err(RepoPathError::EmptySegment),
            "." => return Err(RepoPathError::DotSegment),
            ".." => return Err(RepoPathError::DotDotSegment),
            _ => {}
        }
    }
    Ok(())
}

impl fmt::Display for RepoPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for RepoPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RepoPath({:?})", self.0)
    }
}

impl FromStr for RepoPath {
    type Err = RepoPathError;

    fn from_str(path: &str) -> Result<Self, Self::Err> {
        Self::new(path)
    }
}

impl ToCanonical for RepoPath {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.str(&self.0)
    }
}

impl CanonicalKey for RepoPath {
    fn as_key(&self) -> &str {
        &self.0
    }
}

/// Persistent, scheduling-independent identity of a function-like item (spec §3.2):
/// `(repo_path, qualified_symbol, disambiguator)`, ordered field by field.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SemanticKey {
    repo_path: RepoPath,
    qualified_symbol: String,
    disambiguator: u32,
}

crate::canonical_struct!(SemanticKey {
    repo_path,
    qualified_symbol,
    disambiguator
});

/// Why a [`SemanticKey`] could not be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SemanticKeyError {
    /// Every item has a non-empty qualified symbol (`default`, `<module>`, and
    /// `outer::<anon>` included; IMPLEMENTATION_PLAN.md §7.2).
    #[error("qualified symbol is empty")]
    EmptySymbol,
}

impl SemanticKey {
    /// Builds a key. `qualified_symbol` follows the IMPLEMENTATION_PLAN.md §7.2 naming
    /// tables; `disambiguator` is 0 unless items in one file share a symbol.
    pub fn new(
        repo_path: RepoPath,
        qualified_symbol: impl Into<String>,
        disambiguator: u32,
    ) -> Result<Self, SemanticKeyError> {
        let qualified_symbol = qualified_symbol.into();
        if qualified_symbol.is_empty() {
            return Err(SemanticKeyError::EmptySymbol);
        }
        Ok(Self {
            repo_path,
            qualified_symbol,
            disambiguator,
        })
    }

    /// The file that defines the item.
    pub fn repo_path(&self) -> &RepoPath {
        &self.repo_path
    }

    /// The item's qualified symbol, for example `C::m` or `outer::<anon>`.
    pub fn qualified_symbol(&self) -> &str {
        &self.qualified_symbol
    }

    /// The ordinal among same-named items in the file.
    pub fn disambiguator(&self) -> u32 {
        self.disambiguator
    }
}

/// The role of a call site within a function.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SiteKind {
    /// A call matching a guard rule.
    Guard,
    /// A call matching a sink rule.
    Sink,
    /// A call matching a loader rule.
    Loader,
    /// Any other call.
    Call,
}

crate::canonical_unit_enum!(SiteKind {
    Guard => "guard",
    Sink => "sink",
    Loader => "loader",
    Call => "call",
});

/// Persistent identity of a call site: the enclosing function, the site's role, a callee
/// hint, and the ordinal among sites with the same `(kind, callee_hint)` in that function,
/// so unrelated calls never shift it (IMPLEMENTATION_PLAN.md §7.2).
///
/// A site reached through calls into same-file helpers also carries the call chain that
/// reaches it from the obligation's root: one [`CallLink`] per call, outermost first. The
/// other members then name the site inside the innermost helper. An empty chain is not
/// written, so the canonical bytes of every direct site are unchanged.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SiteKey {
    function: SemanticKey,
    kind: SiteKind,
    callee_hint: String,
    ordinal: u32,
    chain: Vec<CallLink>,
}

impl crate::canon::ToCanonical for SiteKey {
    fn write_canonical(&self, out: crate::canon::ValueWriter<'_>) -> crate::canon::Written {
        let SiteKey {
            function,
            kind,
            callee_hint,
            ordinal,
            chain,
        } = self;
        out.object(|members| {
            members.field("function", function);
            members.field("kind", kind);
            members.field("callee_hint", callee_hint);
            members.field("ordinal", ordinal);
            if !chain.is_empty() {
                members.field("chain", chain);
            }
        })
    }
}

impl fmt::Debug for SiteKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut out = f.debug_struct("SiteKey");
        out.field("function", &self.function)
            .field("kind", &self.kind)
            .field("callee_hint", &self.callee_hint)
            .field("ordinal", &self.ordinal);
        if !self.chain.is_empty() {
            out.field("chain", &self.chain);
        }
        out.finish()
    }
}

/// One call on the chain to a site inside a helper: the calling function and the call's
/// ordinal among that function's calls to same-file helpers, in lowering order.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CallLink {
    function: SemanticKey,
    ordinal: u32,
}

crate::canonical_struct!(CallLink { function, ordinal });

impl CallLink {
    /// Builds a call link.
    pub fn new(function: SemanticKey, ordinal: u32) -> Self {
        Self { function, ordinal }
    }

    /// The calling function.
    pub fn function(&self) -> &SemanticKey {
        &self.function
    }

    /// The call's ordinal among the caller's calls to same-file helpers.
    pub fn ordinal(&self) -> u32 {
        self.ordinal
    }
}

impl SiteKey {
    /// Builds a site key.
    pub fn new(
        function: SemanticKey,
        kind: SiteKind,
        callee_hint: impl Into<String>,
        ordinal: u32,
    ) -> Self {
        Self {
            function,
            kind,
            callee_hint: callee_hint.into(),
            ordinal,
            chain: Vec::new(),
        }
    }

    /// The same site reached through `chain` (outermost call first).
    pub fn with_chain(mut self, chain: Vec<CallLink>) -> Self {
        self.chain = chain;
        self
    }

    /// The calls through which this site is reached, outermost first; empty for a
    /// site in the obligation's own function.
    pub fn chain(&self) -> &[CallLink] {
        &self.chain
    }

    /// The enclosing function.
    pub fn function(&self) -> &SemanticKey {
        &self.function
    }

    /// The site's role.
    pub fn kind(&self) -> SiteKind {
        self.kind
    }

    /// The callee hint the ordinal is counted within.
    pub fn callee_hint(&self) -> &str {
        &self.callee_hint
    }

    /// The ordinal among sites with the same kind and callee hint.
    pub fn ordinal(&self) -> u32 {
        self.ordinal
    }
}

/// Why a string is not a digest in `b3:<64 lowercase hex>` form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DigestParseError {
    /// The text does not start with `b3:`.
    #[error("digest does not start with 'b3:'")]
    MissingPrefix,
    /// The hex part is not exactly 64 characters.
    #[error("digest hex is not 64 characters")]
    BadLength,
    /// The hex part has a character outside `0-9a-f`.
    #[error("digest hex has a character outside 0-9a-f")]
    BadHexDigit,
}

/// A 32-byte BLAKE3 digest: file contents, snapshot digests, and policy versions.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentDigest([u8; 32]);

impl ContentDigest {
    /// Plain BLAKE3 of raw bytes, for file contents.
    pub fn of_bytes(bytes: &[u8]) -> Self {
        Self(*blake3::hash(bytes).as_bytes())
    }

    /// Snapshot digest of a canonical inputs manifest ([`contexts::SNAPSHOT`]).
    pub fn snapshot<T: ToCanonical + ?Sized>(manifest: &T) -> Self {
        Self(derive(contexts::SNAPSHOT, manifest))
    }

    /// Policy version of a canonicalized policy document ([`contexts::POLICY`]).
    pub fn policy<T: ToCanonical + ?Sized>(document: &T) -> Self {
        Self(derive(contexts::POLICY, document))
    }

    /// Wraps raw digest bytes.
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// The raw digest bytes.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// BLAKE3 in key-derivation mode over the compact canonical bytes of `value`.
fn derive<T: ToCanonical + ?Sized>(context: &str, value: &T) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new_derive_key(context);
    hasher.update(to_compact_string(value).as_bytes());
    *hasher.finalize().as_bytes()
}

fn hex_value(digit: u8) -> Result<u8, DigestParseError> {
    match digit {
        b'0'..=b'9' => Ok(digit - b'0'),
        b'a'..=b'f' => Ok(digit - b'a' + 10),
        _ => Err(DigestParseError::BadHexDigit),
    }
}

fn parse_digest(text: &str) -> Result<[u8; 32], DigestParseError> {
    let hex = text
        .strip_prefix("b3:")
        .ok_or(DigestParseError::MissingPrefix)?;
    if hex.len() != 64 {
        return Err(DigestParseError::BadLength);
    }
    let (pairs, _) = hex.as_bytes().as_chunks::<2>();
    let mut bytes = [0_u8; 32];
    for (byte, [high, low]) in bytes.iter_mut().zip(pairs) {
        *byte = (hex_value(*high)? << 4) | hex_value(*low)?;
    }
    Ok(bytes)
}

fn write_digest(bytes: &[u8; 32], f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("b3:")?;
    for byte in bytes {
        write!(f, "{byte:02x}")?;
    }
    Ok(())
}

impl fmt::Display for ContentDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_digest(&self.0, f)
    }
}

impl fmt::Debug for ContentDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ContentDigest({self})")
    }
}

impl FromStr for ContentDigest {
    type Err = DigestParseError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        parse_digest(text).map(Self)
    }
}

impl ToCanonical for ContentDigest {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.str(&self.to_string())
    }
}

/// Defines a typed identity digest with its own derivation context.
macro_rules! derived_id {
    ($(#[$doc:meta])* $name:ident, $context:path) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(ContentDigest);

        impl $name {
            /// Derives the identity from the compact canonical bytes of `input`.
            pub fn derive<T: ToCanonical + ?Sized>(input: &T) -> Self {
                Self(ContentDigest(derive($context, input)))
            }

            /// The underlying digest.
            pub fn as_digest(&self) -> &ContentDigest {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", stringify!($name), self.0)
            }
        }

        impl FromStr for $name {
            type Err = DigestParseError;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                text.parse().map(Self)
            }
        }

        impl ToCanonical for $name {
            fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
                self.0.write_canonical(out)
            }
        }
    };
}

derived_id!(
    /// Identity of a verification obligation: H(slice root, site, stable requirement).
    /// Value labels, `policy_version`, and the snapshot digest are excluded from the input
    /// (IMPLEMENTATION_PLAN.md §7.2), so the ID survives unrelated edits.
    ObligationId,
    contexts::OBLIGATION
);

derived_id!(
    /// Identity of one evidence item: H(the canonical item without its `id`). It changes
    /// whenever the evidence content changes.
    EvidenceId,
    contexts::EVIDENCE
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::proptest_config;
    use proptest::collection::vec;
    use proptest::prelude::*;

    fn path(text: &str) -> RepoPath {
        RepoPath::new(text).unwrap()
    }

    fn key(repo_path: &str, symbol: &str, disambiguator: u32) -> SemanticKey {
        SemanticKey::new(path(repo_path), symbol, disambiguator).unwrap()
    }

    /// The §6.2 report example's `slice_root`.
    fn example_key() -> SemanticKey {
        key("src/workspace.ts", "updateWorkspace", 0)
    }

    /// Hand-written canonical bytes of [`example_key`].
    const EXAMPLE_KEY_BYTES: &str = r#"{"repo_path":"src/workspace.ts","qualified_symbol":"updateWorkspace","disambiguator":0}"#;

    // Goldens from an independent program that calls `blake3::derive_key` with the context
    // strings copied from IMPLEMENTATION_PLAN.md §7.2 and EXAMPLE_KEY_BYTES as input
    // (recorded in §19, A1).
    const GOLDEN_PLAIN: &str =
        "b3:c7bcab1f002e9b043f64e919e3327578675794f81ec84b53b06925eb385c99f1";
    const GOLDEN_SNAPSHOT: &str =
        "b3:4a45969f123e8a4a4cc5b84e537540e11f7a087409f1b3eb47f506d94024b8ea";
    const GOLDEN_POLICY: &str =
        "b3:3f79e78a9e91ecd3641206c94b1bd14786554e6687b221254e51b55f82a0d78c";
    const GOLDEN_OBLIGATION: &str =
        "b3:6fdaf8fb127c4aef27cbbb33c3c4768419243c808484bed82081247ec02504aa";
    const GOLDEN_EVIDENCE: &str =
        "b3:a9f724897da6ef40ffffc3b0744d6c1be858fc4b7bcaca46fc09d689808c8db3";

    // ---- RepoPath -------------------------------------------------------------------

    #[test]
    fn repo_path_accepts_relative_paths_unchanged() {
        for text in [
            "src/workspace.ts",
            "a",
            "Src/A.ts",
            "a b/c-d.ts",
            ".hidden/x",
            "a..b/...",
            "É/ü.py",
        ] {
            assert_eq!(
                RepoPath::new(text).map(|p| p.as_str().to_owned()),
                Ok(text.to_owned())
            );
        }
    }

    #[test]
    fn repo_path_rejects_each_forbidden_form() {
        use RepoPathError::*;
        let cases = [
            ("", Empty),
            ("a\0b", Nul),
            ("a\\b", Backslash),
            ("/a", LeadingSlash),
            ("/", LeadingSlash),
            ("a//b", EmptySegment),
            ("a/", EmptySegment),
            ("a/./b", DotSegment),
            (".", DotSegment),
            ("../a", DotDotSegment),
            ("a/..", DotDotSegment),
        ];
        for (text, expected) in cases {
            assert_eq!(RepoPath::new(text), Err(expected), "{text:?}");
        }
    }

    #[test]
    fn repo_path_rejects_non_utf8_bytes() {
        assert_eq!(
            RepoPath::from_bytes(b"src/\xffa.ts"),
            Err(RepoPathError::NonUtf8)
        );
        assert_eq!(RepoPath::from_bytes(b"src/a.ts"), Ok(path("src/a.ts")));
    }

    #[test]
    fn repo_path_orders_by_bytes_and_is_case_sensitive() {
        let mut paths = [path("b.ts"), path("a/b.ts"), path("a.ts"), path("B.ts")];
        paths.sort();
        let sorted: Vec<&str> = paths.iter().map(RepoPath::as_str).collect();
        assert_eq!(sorted, ["B.ts", "a.ts", "a/b.ts", "b.ts"]);
    }

    // ---- SemanticKey and SiteKey ----------------------------------------------------

    #[test]
    fn semantic_key_rejects_an_empty_symbol() {
        assert_eq!(
            SemanticKey::new(path("a.ts"), "", 0),
            Err(SemanticKeyError::EmptySymbol)
        );
    }

    #[test]
    fn semantic_key_canonical_bytes_match_the_report_example() {
        assert_eq!(to_compact_string(&example_key()), EXAMPLE_KEY_BYTES);
    }

    #[test]
    fn semantic_key_orders_by_path_then_symbol_then_numeric_disambiguator() {
        let mut keys = vec![
            key("b.ts", "a", 0),
            key("a.ts", "f", 10),
            key("a.ts", "f", 2),
            key("a.ts", "C::m", 0),
        ];
        keys.sort();
        assert_eq!(
            keys,
            [
                key("a.ts", "C::m", 0),
                key("a.ts", "f", 2),
                key("a.ts", "f", 10),
                key("b.ts", "a", 0),
            ]
        );
    }

    #[test]
    fn site_key_canonical_bytes_are_fixed() {
        let site = SiteKey::new(
            key("src/workspace.ts", "renameJoin", 0),
            SiteKind::Sink,
            "saveWorkspace",
            0,
        );
        assert_eq!(
            to_compact_string(&site),
            r#"{"function":{"repo_path":"src/workspace.ts","qualified_symbol":"renameJoin","disambiguator":0},"kind":"sink","callee_hint":"saveWorkspace","ordinal":0}"#
        );
    }

    #[test]
    fn site_key_chain_is_written_only_when_present() {
        let direct = SiteKey::new(key("src/a.ts", "save", 0), SiteKind::Sink, "query", 0);
        assert_eq!(
            to_compact_string(&direct.clone().with_chain(Vec::new())),
            to_compact_string(&direct)
        );
        assert_eq!(
            format!("{:?}", direct.clone().with_chain(Vec::new())),
            format!("{direct:?}")
        );
        let first = direct
            .clone()
            .with_chain(vec![CallLink::new(key("src/a.ts", "run", 0), 0)]);
        let second = direct
            .clone()
            .with_chain(vec![CallLink::new(key("src/a.ts", "run", 0), 1)]);
        assert_eq!(
            to_compact_string(&first),
            r#"{"function":{"repo_path":"src/a.ts","qualified_symbol":"save","disambiguator":0},"kind":"sink","callee_hint":"query","ordinal":0,"chain":[{"function":{"repo_path":"src/a.ts","qualified_symbol":"run","disambiguator":0},"ordinal":0}]}"#
        );
        assert_ne!(to_compact_string(&first), to_compact_string(&second));
        assert_ne!(first, direct);
        assert_eq!(first.chain().len(), 1);
        assert_eq!(first.chain()[0].ordinal(), 0);
    }

    #[test]
    fn site_kinds_have_lowercase_names() {
        let kinds = [
            SiteKind::Guard,
            SiteKind::Sink,
            SiteKind::Loader,
            SiteKind::Call,
        ];
        assert_eq!(
            to_compact_string(&kinds.to_vec()),
            r#"["guard","sink","loader","call"]"#
        );
    }

    // ---- digests --------------------------------------------------------------------

    #[test]
    fn plain_digest_matches_published_blake3_vectors() {
        assert_eq!(
            ContentDigest::of_bytes(b"").to_string(),
            "b3:af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
        );
        assert_eq!(
            ContentDigest::of_bytes(b"abc").to_string(),
            "b3:6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"
        );
    }

    #[test]
    fn context_strings_match_the_plan() {
        assert_eq!(contexts::SNAPSHOT, "veryn 2026-12 snapshot v0");
        assert_eq!(contexts::POLICY, "veryn 2026-12 policy v0");
        assert_eq!(contexts::OBLIGATION, "veryn 2026-12 obligation v0");
        assert_eq!(contexts::EVIDENCE, "veryn 2026-12 evidence v0");
    }

    #[test]
    fn derived_digests_match_independent_goldens() {
        let input = example_key();
        assert_eq!(
            ContentDigest::of_bytes(EXAMPLE_KEY_BYTES.as_bytes()).to_string(),
            GOLDEN_PLAIN
        );
        assert_eq!(ContentDigest::snapshot(&input).to_string(), GOLDEN_SNAPSHOT);
        assert_eq!(ContentDigest::policy(&input).to_string(), GOLDEN_POLICY);
        assert_eq!(ObligationId::derive(&input).to_string(), GOLDEN_OBLIGATION);
        assert_eq!(EvidenceId::derive(&input).to_string(), GOLDEN_EVIDENCE);
    }

    #[test]
    fn identical_input_under_each_context_gives_distinct_digests() {
        let input = example_key();
        let digests = [
            ContentDigest::of_bytes(to_compact_string(&input).as_bytes()),
            ContentDigest::snapshot(&input),
            ContentDigest::policy(&input),
            *ObligationId::derive(&input).as_digest(),
            *EvidenceId::derive(&input).as_digest(),
        ];
        for (i, a) in digests.iter().enumerate() {
            for b in &digests[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    #[test]
    fn derivation_hashes_the_compact_canonical_bytes() {
        let input = example_key();
        let bytes = to_compact_string(&input);
        assert_eq!(
            ObligationId::derive(&input).as_digest().as_bytes(),
            &blake3::derive_key(contexts::OBLIGATION, bytes.as_bytes())
        );
        assert_eq!(
            EvidenceId::derive(&input).as_digest().as_bytes(),
            &blake3::derive_key(contexts::EVIDENCE, bytes.as_bytes())
        );
    }

    #[test]
    fn digests_are_written_as_canonical_strings() {
        let id = ObligationId::derive(&example_key());
        assert_eq!(to_compact_string(&id), format!("\"{GOLDEN_OBLIGATION}\""));
        assert_eq!(
            format!("{id:?}"),
            format!("ObligationId({GOLDEN_OBLIGATION})")
        );
    }

    #[test]
    fn digest_parsing_rejects_malformed_text() {
        use DigestParseError::*;
        let hex = &GOLDEN_OBLIGATION[3..];
        let cases = [
            (hex.to_owned(), MissingPrefix),
            (format!("B3:{hex}"), MissingPrefix),
            (format!("b3:{}", &hex[1..]), BadLength),
            (format!("b3:{hex}0"), BadLength),
            (format!("b3:{}", hex.to_uppercase()), BadHexDigit),
            (format!("b3:g{}", &hex[1..]), BadHexDigit),
        ];
        for (text, expected) in cases {
            assert_eq!(text.parse::<ContentDigest>(), Err(expected), "{text:?}");
        }
        assert_eq!(
            GOLDEN_OBLIGATION.parse::<ObligationId>(),
            Ok(ObligationId::derive(&example_key()))
        );
    }

    // ---- properties -----------------------------------------------------------------

    fn segment() -> impl Strategy<Value = String> {
        vec(
            any::<char>().prop_filter("separator, backslash, or NUL", |c| {
                !matches!(c, '/' | '\\' | '\0')
            }),
            1..8,
        )
        .prop_map(|chars| chars.into_iter().collect::<String>())
        .prop_filter("dot segment", |s| s != "." && s != "..")
    }

    fn valid_path() -> impl Strategy<Value = String> {
        vec(segment(), 1..6).prop_map(|segments| segments.join("/"))
    }

    fn semantic_key() -> impl Strategy<Value = SemanticKey> {
        (valid_path(), vec(any::<char>(), 1..12), any::<u32>()).prop_map(|(p, symbol, d)| {
            SemanticKey::new(path(&p), symbol.into_iter().collect::<String>(), d).unwrap()
        })
    }

    fn rebuild(value: &serde_json::Value) -> Option<SemanticKey> {
        let repo_path = RepoPath::new(value.get("repo_path")?.as_str()?).ok()?;
        let symbol = value.get("qualified_symbol")?.as_str()?;
        let disambiguator = u32::try_from(value.get("disambiguator")?.as_u64()?).ok()?;
        SemanticKey::new(repo_path, symbol, disambiguator).ok()
    }

    proptest! {
        #![proptest_config(proptest_config())]

        #[test]
        fn prop_valid_paths_are_accepted_unchanged(text in valid_path()) {
            let parsed = RepoPath::new(&text);
            prop_assert_eq!(parsed.as_ref().map(RepoPath::as_str), Ok(text.as_str()));
        }

        #[test]
        fn prop_a_forbidden_segment_anywhere_is_rejected(
            segments in vec(segment(), 1..6),
            position in any::<prop::sample::Index>(),
            (bad, expected) in prop_oneof![
                Just(("", RepoPathError::EmptySegment)),
                Just((".", RepoPathError::DotSegment)),
                Just(("..", RepoPathError::DotDotSegment)),
            ],
        ) {
            let mut segments = segments;
            // Index 0 with an empty segment would be a leading slash, reported first.
            let at = 1 + position.index(segments.len());
            segments.insert(at, bad.to_owned());
            prop_assert_eq!(RepoPath::new(&segments.join("/")), Err(expected));
        }

        #[test]
        fn prop_backslash_nul_or_leading_slash_is_rejected(
            text in valid_path(),
            position in any::<prop::sample::Index>(),
            (bad, expected) in prop_oneof![
                Just(('\\', RepoPathError::Backslash)),
                Just(('\0', RepoPathError::Nul)),
            ],
        ) {
            let mut chars: Vec<char> = text.chars().collect();
            chars.insert(position.index(chars.len() + 1), bad);
            prop_assert_eq!(RepoPath::new(&chars.into_iter().collect::<String>()), Err(expected));
            prop_assert_eq!(RepoPath::new(&format!("/{text}")), Err(RepoPathError::LeadingSlash));
        }

        #[test]
        fn prop_semantic_key_round_trips_through_canonical_json(original in semantic_key()) {
            for text in [to_compact_string(&original), crate::canon::to_pretty_document(&original)] {
                let value: serde_json::Value = serde_json::from_str(&text)
                    .map_err(|err| TestCaseError::fail(format!("{err}: {text:?}")))?;
                prop_assert_eq!(rebuild(&value), Some(original.clone()));
            }
        }

        #[test]
        fn prop_semantic_key_order_is_field_tuple_order(a in semantic_key(), b in semantic_key()) {
            let tuple = |k: &SemanticKey| (k.repo_path().as_str().to_owned(), k.qualified_symbol().to_owned(), k.disambiguator());
            prop_assert_eq!(a.cmp(&b), tuple(&a).cmp(&tuple(&b)));
        }

        #[test]
        fn prop_digest_text_round_trips(bytes in any::<[u8; 32]>()) {
            let digest = ContentDigest::from_bytes(bytes);
            let text = digest.to_string();
            prop_assert_eq!(text.len(), 67);
            prop_assert_eq!(text.parse::<ContentDigest>(), Ok(digest));
        }
    }
}
