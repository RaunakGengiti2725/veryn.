//! The record envelope: a fixed, hand-written binary header in front of an opaque payload.
//!
//! [`decode`] borrows from the input and never allocates, so a hostile length field
//! cannot make it reserve memory. It checks fields in file order and stops at the first
//! one that is wrong.

use veryn_core::id::ContentDigest;

/// First eight bytes of every record file.
pub const MAGIC: [u8; 8] = *b"VERYNREC";

/// Version of the envelope layout in this file. A record with any other value is
/// rebuilt, never reinterpreted.
pub const SCHEMA: u32 = 1;

/// Longest accepted analyzer version, in bytes.
pub const MAX_ANALYZER_VERSION_BYTES: usize = 255;

/// Bytes of envelope in front of the payload. The version is at most
/// [`MAX_ANALYZER_VERSION_BYTES`], so this cannot overflow.
pub(super) fn header_len(analyzer_version: &AnalyzerVersion) -> usize {
    MAGIC.len() + 4 + 2 + analyzer_version.as_bytes().len() + 32 + 8 + 32
}

/// Identifies the build that wrote a record: every byte of it must match for a record
/// to be read back.
///
/// The store never interprets it. The caller folds in everything that changes what a
/// payload means without changing its key: the analyzer release, the payload encoding
/// and the version of the library that encodes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalyzerVersion(Vec<u8>);

/// The analyzer version is longer than [`MAX_ANALYZER_VERSION_BYTES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("analyzer version is {len} bytes; the limit is {MAX_ANALYZER_VERSION_BYTES}")]
pub struct AnalyzerVersionTooLong {
    /// The rejected length.
    pub len: usize,
}

impl AnalyzerVersion {
    /// Wraps version bytes of at most [`MAX_ANALYZER_VERSION_BYTES`].
    pub fn new(bytes: &[u8]) -> Result<Self, AnalyzerVersionTooLong> {
        if bytes.len() > MAX_ANALYZER_VERSION_BYTES {
            return Err(AnalyzerVersionTooLong { len: bytes.len() });
        }
        Ok(Self(bytes.to_vec()))
    }

    /// The version bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// The length as the envelope stores it. `new` caps it at
    /// [`MAX_ANALYZER_VERSION_BYTES`], so the cast keeps every bit.
    fn len_u16(&self) -> u16 {
        self.0.len() as u16
    }
}

/// Why a record cannot be trusted. Every reason means the same thing to the caller:
/// recompute the payload and write it again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidReason {
    /// The record path, or its shard directory, is a symlink, a directory where a file
    /// should be, or a special file. It was not opened.
    #[error("record path is not a regular file in a real directory")]
    NotRegularFile,
    /// The record file could not be opened or read.
    #[error("record cannot be read: {0}")]
    Unreadable(std::io::ErrorKind),
    /// The file is larger than any record the store would write. Nothing from it is
    /// used. A file over the limit when it is opened is not read at all; one that grows
    /// past the limit while being read is read only up to the limit plus one byte.
    #[error("record file is larger than the store's limit")]
    TooLarge,
    /// The file ends inside the header.
    #[error("record header is truncated")]
    TruncatedHeader,
    /// The file does not start with [`MAGIC`].
    #[error("record has the wrong magic")]
    WrongMagic,
    /// The envelope layout version is not [`SCHEMA`].
    #[error("record envelope schema is {found}, not {SCHEMA}")]
    SchemaSkew {
        /// The schema the file declares.
        found: u32,
    },
    /// The record was written by a build with a different analyzer version.
    #[error("record was written by a different analyzer version")]
    AnalyzerVersionSkew,
    /// The record was written for a different key (a file copied or moved in the store).
    #[error("record belongs to a different key")]
    KeyMismatch,
    /// The payload length the header declares is not the number of bytes after the
    /// header: the file is truncated or has trailing bytes.
    #[error("record declares {declared} payload bytes but has {actual}")]
    LengthMismatch {
        /// The payload length in the header.
        declared: u64,
        /// The bytes actually present after the header.
        actual: u64,
    },
    /// The payload does not hash to the digest in the header.
    #[error("record payload does not match its BLAKE3 digest")]
    PayloadDigestMismatch,
}

/// The exact bytes of the record file for `payload` under `key`.
///
/// Layout, integers little-endian, no padding:
///
/// | bytes | field |
/// |---|---|
/// | 8 | [`MAGIC`] |
/// | 4 | [`SCHEMA`] as `u32` |
/// | 2 | analyzer version length `n` as `u16` |
/// | `n` | analyzer version |
/// | 32 | key |
/// | 8 | payload length as `u64` |
/// | 32 | BLAKE3 of the payload |
/// | rest | payload |
///
/// The bytes depend only on the three arguments: no time, host, or path goes in.
pub fn encode(key: &ContentDigest, analyzer_version: &AnalyzerVersion, payload: &[u8]) -> Vec<u8> {
    let version = analyzer_version.as_bytes();
    let mut out = Vec::with_capacity(header_len(analyzer_version) + payload.len());
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&SCHEMA.to_le_bytes());
    out.extend_from_slice(&analyzer_version.len_u16().to_le_bytes());
    out.extend_from_slice(version);
    out.extend_from_slice(key.as_bytes());
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(blake3::hash(payload).as_bytes());
    out.extend_from_slice(payload);
    out
}

/// Splits `N` bytes off the front, or reports a truncated header.
fn take<'a, const N: usize>(rest: &mut &'a [u8]) -> Result<&'a [u8; N], InvalidReason> {
    let (head, tail) = rest
        .split_first_chunk::<N>()
        .ok_or(InvalidReason::TruncatedHeader)?;
    *rest = tail;
    Ok(head)
}

/// The payload inside `bytes`, if `bytes` is exactly the record [`encode`] produces for
/// `key` and `analyzer_version` with some payload.
///
/// `bytes` must be the whole file. Nothing is trusted before it is checked: magic,
/// schema, analyzer version, key, declared length against the real length, then the
/// payload digest.
pub fn decode<'a>(
    bytes: &'a [u8],
    key: &ContentDigest,
    analyzer_version: &AnalyzerVersion,
) -> Result<&'a [u8], InvalidReason> {
    let mut rest = bytes;
    if take::<8>(&mut rest)? != &MAGIC {
        return Err(InvalidReason::WrongMagic);
    }
    let found = u32::from_le_bytes(*take(&mut rest)?);
    if found != SCHEMA {
        return Err(InvalidReason::SchemaSkew { found });
    }
    let version = analyzer_version.as_bytes();
    if u16::from_le_bytes(*take(&mut rest)?) != analyzer_version.len_u16() {
        return Err(InvalidReason::AnalyzerVersionSkew);
    }
    let (found_version, tail) = rest
        .split_at_checked(version.len())
        .ok_or(InvalidReason::TruncatedHeader)?;
    rest = tail;
    if found_version != version {
        return Err(InvalidReason::AnalyzerVersionSkew);
    }
    if take::<32>(&mut rest)? != key.as_bytes() {
        return Err(InvalidReason::KeyMismatch);
    }
    let declared = u64::from_le_bytes(*take(&mut rest)?);
    let digest = take::<32>(&mut rest)?;
    let actual = rest.len() as u64;
    if declared != actual {
        return Err(InvalidReason::LengthMismatch { declared, actual });
    }
    // `blake3::Hash` compares in constant time; the digest here is an integrity check,
    // not a secret, so either comparison would do.
    if blake3::hash(rest) != blake3::Hash::from_bytes(*digest) {
        return Err(InvalidReason::PayloadDigestMismatch);
    }
    Ok(rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> ContentDigest {
        ContentDigest::of_bytes(b"key")
    }

    fn version() -> AnalyzerVersion {
        AnalyzerVersion::new(b"veryn-test 1").unwrap()
    }

    #[test]
    fn header_len_matches_encoding_of_an_empty_payload() {
        let bytes = encode(&key(), &version(), b"");
        assert_eq!(bytes.len(), header_len(&version()));
        assert_eq!(decode(&bytes, &key(), &version()), Ok(&b""[..]));
    }

    #[test]
    fn layout_is_pinned_byte_for_byte() {
        let version = AnalyzerVersion::new(b"v1").unwrap();
        let bytes = encode(&key(), &version, b"abc");
        let mut expected = Vec::new();
        expected.extend_from_slice(b"VERYNREC");
        expected.extend_from_slice(&[1, 0, 0, 0]);
        expected.extend_from_slice(&[2, 0]);
        expected.extend_from_slice(b"v1");
        expected.extend_from_slice(key().as_bytes());
        expected.extend_from_slice(&[3, 0, 0, 0, 0, 0, 0, 0]);
        expected.extend_from_slice(blake3::hash(b"abc").as_bytes());
        expected.extend_from_slice(b"abc");
        assert_eq!(bytes, expected);
    }

    #[test]
    fn analyzer_version_length_is_bounded() {
        assert!(AnalyzerVersion::new(&[7; MAX_ANALYZER_VERSION_BYTES]).is_ok());
        assert_eq!(
            AnalyzerVersion::new(&[7; MAX_ANALYZER_VERSION_BYTES + 1]),
            Err(AnalyzerVersionTooLong {
                len: MAX_ANALYZER_VERSION_BYTES + 1
            })
        );
    }

    #[test]
    fn a_huge_declared_length_is_a_mismatch_not_an_allocation() {
        let mut bytes = encode(&key(), &version(), b"abc");
        let at = header_len(&version()) - 40;
        bytes[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
        assert_eq!(
            decode(&bytes, &key(), &version()),
            Err(InvalidReason::LengthMismatch {
                declared: u64::MAX,
                actual: 3
            })
        );
    }
}
