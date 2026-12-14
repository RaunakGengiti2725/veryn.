//! Envelope tests for the record store: every way a record's bytes can be wrong is
//! detected, with no file system involved.

use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use veryn_core::id::ContentDigest;
use veryn_store::record::{
    AnalyzerVersion, InvalidReason, MAGIC, MAX_ANALYZER_VERSION_BYTES, SCHEMA, decode, encode,
};

const VERSION: &[u8] = b"veryn 0.0.0 test";

fn key() -> ContentDigest {
    ContentDigest::of_bytes(b"some complete cache key")
}

fn version() -> AnalyzerVersion {
    AnalyzerVersion::new(VERSION).unwrap()
}

fn record(payload: &[u8]) -> Vec<u8> {
    encode(&key(), &version(), payload)
}

fn check(bytes: &[u8]) -> Result<&[u8], InvalidReason> {
    decode(bytes, &key(), &version())
}

// Field offsets, derived from the documented layout.
const SCHEMA_AT: usize = MAGIC.len();
const VERSION_LEN_AT: usize = SCHEMA_AT + 4;
const VERSION_AT: usize = VERSION_LEN_AT + 2;
const KEY_AT: usize = VERSION_AT + VERSION.len();
const PAYLOAD_LEN_AT: usize = KEY_AT + 32;
const DIGEST_AT: usize = PAYLOAD_LEN_AT + 8;
const PAYLOAD_AT: usize = DIGEST_AT + 32;

#[test]
fn the_header_is_as_long_as_the_documented_fields() {
    assert_eq!(record(b"").len(), PAYLOAD_AT);
    assert_eq!(record(b"abc").len(), PAYLOAD_AT + 3);
}

/// Bytes from hex text; spaces and line breaks are ignored.
fn unhex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text
        .bytes()
        .filter(|c| !c.is_ascii_whitespace())
        .map(|c| match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            other => panic!("not a hex digit: {other}"),
        })
        .collect();
    assert_eq!(digits.len() % 2, 0);
    digits
        .chunks(2)
        .map(|pair| pair[0] << 4 | pair[1])
        .collect()
}

/// A whole record written out by hand, digest included, so the expectation does not
/// come from the code under test. The digest is the published BLAKE3 of "abc".
const HAND_ASSEMBLED: &str = "
    56 45 52 59 4e 52 45 43
    01 00 00 00
    02 00
    76 31
    11 11 11 11 11 11 11 11 11 11 11 11 11 11 11 11
    11 11 11 11 11 11 11 11 11 11 11 11 11 11 11 11
    03 00 00 00 00 00 00 00
    64 37 b3 ac 38 46 51 33 ff b6 3b 75 27 3a 8d b5
    48 c5 58 46 5d 79 db 03 fd 35 9c 6c d5 bd 9d 85
    61 62 63
";

#[test]
fn a_hand_assembled_record_decodes_and_is_what_encode_writes() {
    let bytes = unhex(HAND_ASSEMBLED);
    let key = ContentDigest::from_bytes([0x11; 32]);
    let version = AnalyzerVersion::new(b"v1").unwrap();
    assert_eq!(decode(&bytes, &key, &version), Ok(&b"abc"[..]));
    assert_eq!(encode(&key, &version, b"abc"), bytes);
}

#[test]
fn the_digest_field_holds_the_published_blake3_of_the_payload() {
    let vectors: [(&[u8], &str); 2] = [
        (
            b"",
            "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
        ),
        (
            b"abc",
            "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85",
        ),
    ];
    for (payload, digest) in vectors {
        let bytes = record(payload);
        assert_eq!(&bytes[DIGEST_AT..PAYLOAD_AT], &unhex(digest)[..]);
        assert_eq!(check(&bytes), Ok(payload));
    }
}

#[test]
fn round_trips_payloads_of_several_sizes() {
    for payload in [&b""[..], b"x", b"hello record", &[0xAB; 70_000]] {
        let bytes = record(payload);
        assert_eq!(check(&bytes), Ok(payload));
    }
}

#[test]
fn encoding_is_deterministic() {
    assert_eq!(record(b"same"), record(b"same"));
    assert_ne!(record(b"same"), record(b"other"));
}

/// Flips every bit of every byte in `range` and returns the reasons seen.
fn flip_each_bit(range: std::ops::Range<usize>) -> Vec<InvalidReason> {
    let original = record(b"payload bytes");
    let mut reasons = Vec::new();
    for at in range {
        for bit in 0..8 {
            let mut bytes = original.clone();
            bytes[at] ^= 1 << bit;
            reasons.push(check(&bytes).expect_err("a flipped bit must be detected"));
        }
    }
    reasons
}

#[test]
fn a_bit_flip_in_the_magic_is_wrong_magic() {
    for reason in flip_each_bit(0..SCHEMA_AT) {
        assert_eq!(reason, InvalidReason::WrongMagic);
    }
}

#[test]
fn a_bit_flip_in_the_schema_is_schema_skew() {
    for reason in flip_each_bit(SCHEMA_AT..VERSION_LEN_AT) {
        assert!(matches!(reason, InvalidReason::SchemaSkew { found } if found != SCHEMA));
    }
}

#[test]
fn a_bit_flip_in_the_analyzer_version_or_its_length_is_version_skew() {
    for reason in flip_each_bit(VERSION_LEN_AT..KEY_AT) {
        assert_eq!(reason, InvalidReason::AnalyzerVersionSkew);
    }
}

#[test]
fn a_bit_flip_in_the_key_is_key_mismatch() {
    for reason in flip_each_bit(KEY_AT..PAYLOAD_LEN_AT) {
        assert_eq!(reason, InvalidReason::KeyMismatch);
    }
}

#[test]
fn a_bit_flip_in_the_payload_length_is_length_mismatch() {
    for reason in flip_each_bit(PAYLOAD_LEN_AT..DIGEST_AT) {
        assert!(matches!(
            reason,
            InvalidReason::LengthMismatch { declared, actual: 13 } if declared != 13
        ));
    }
}

#[test]
fn a_bit_flip_in_the_digest_or_the_payload_is_digest_mismatch() {
    let len = record(b"payload bytes").len();
    for reason in flip_each_bit(DIGEST_AT..len) {
        assert_eq!(reason, InvalidReason::PayloadDigestMismatch);
    }
}

#[test]
fn every_proper_prefix_is_rejected() {
    let bytes = record(b"short");
    for len in 0..bytes.len() {
        let reason = check(&bytes[..len]).expect_err("a truncated record must be detected");
        if len < PAYLOAD_AT {
            assert_eq!(reason, InvalidReason::TruncatedHeader, "prefix {len}");
        } else {
            assert_eq!(
                reason,
                InvalidReason::LengthMismatch {
                    declared: 5,
                    actual: (len - PAYLOAD_AT) as u64
                },
                "prefix {len}"
            );
        }
    }
}

#[test]
fn trailing_bytes_are_rejected() {
    let mut bytes = record(b"short");
    bytes.push(0);
    assert_eq!(
        check(&bytes),
        Err(InvalidReason::LengthMismatch {
            declared: 5,
            actual: 6
        })
    );
}

#[test]
fn a_record_for_another_schema_is_skew() {
    let mut bytes = record(b"p");
    bytes[SCHEMA_AT..VERSION_LEN_AT].copy_from_slice(&(SCHEMA + 1).to_le_bytes());
    assert_eq!(
        check(&bytes),
        Err(InvalidReason::SchemaSkew { found: SCHEMA + 1 })
    );
}

#[test]
fn a_record_from_another_analyzer_version_is_skew() {
    let payload = b"p";
    for other in [&b"veryn 0.0.1 test"[..], b"veryn 0.0.0 test+", b"", b"v"] {
        let bytes = encode(&key(), &AnalyzerVersion::new(other).unwrap(), payload);
        assert_eq!(
            check(&bytes),
            Err(InvalidReason::AnalyzerVersionSkew),
            "{other:?}"
        );
    }
}

#[test]
fn a_record_for_another_key_is_rejected() {
    let bytes = encode(&ContentDigest::of_bytes(b"other"), &version(), b"p");
    assert_eq!(check(&bytes), Err(InvalidReason::KeyMismatch));
}

#[test]
fn the_analyzer_version_limit_is_255_bytes() {
    assert_eq!(MAX_ANALYZER_VERSION_BYTES, 255);
    assert!(AnalyzerVersion::new(&[b'v'; 255]).is_ok());
    assert!(AnalyzerVersion::new(&[b'v'; 256]).is_err());
}

// A fixed seed makes every run explore the same cases, and no failure file is written
// into the source tree.
proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        rng_seed: RngSeed::Fixed(0xb2_5709),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn arbitrary_bytes_never_panic_and_only_decode_as_an_exact_encoding(
        bytes in proptest::collection::vec(any::<u8>(), 0..300),
    ) {
        if let Ok(payload) = check(&bytes) {
            prop_assert_eq!(record(payload), bytes);
        }
    }

    /// Random bytes almost never get past the magic. A valid record cut at a random
    /// point and continued with random bytes reaches every later check.
    #[test]
    fn a_valid_prefix_followed_by_arbitrary_bytes_only_decodes_as_an_exact_encoding(
        payload in proptest::collection::vec(any::<u8>(), 0..64),
        cut in any::<proptest::sample::Index>(),
        tail in proptest::collection::vec(any::<u8>(), 0..80),
    ) {
        let original = record(&payload);
        let mut bytes = original[..cut.index(original.len() + 1)].to_vec();
        bytes.extend_from_slice(&tail);
        match check(&bytes) {
            Ok(decoded) => prop_assert_eq!(record(decoded), bytes),
            Err(_) => prop_assert_ne!(bytes, original),
        }
    }

    #[test]
    fn a_mutated_record_never_yields_a_different_payload(
        payload in proptest::collection::vec(any::<u8>(), 0..200),
        edits in proptest::collection::vec((any::<proptest::sample::Index>(), any::<u8>()), 1..8),
        cut in proptest::option::of(any::<proptest::sample::Index>()),
        extra in proptest::collection::vec(any::<u8>(), 0..8),
    ) {
        let original = record(&payload);
        let mut bytes = original.clone();
        for (at, value) in edits {
            let at = at.index(bytes.len());
            bytes[at] = value;
        }
        if let Some(cut) = cut {
            bytes.truncate(cut.index(bytes.len() + 1));
        }
        bytes.extend_from_slice(&extra);
        match check(&bytes) {
            Ok(decoded) => {
                prop_assert_eq!(decoded, &payload[..]);
                prop_assert_eq!(bytes, original);
            }
            Err(_) => prop_assert_ne!(bytes, original),
        }
    }
}

/// The cut-and-continue shape used above really does reach the checks behind the
/// magic: over every cut of one record, each kind of envelope failure appears.
#[test]
fn cutting_a_record_and_refilling_it_reaches_every_check() {
    let original = record(b"payload bytes");
    let mut seen = std::collections::BTreeSet::new();
    for cut in 0..=original.len() {
        for fill in [0x00_u8, 0x5a, 0xff] {
            let mut bytes = original[..cut].to_vec();
            bytes.resize(original.len(), fill);
            let name = match check(&bytes) {
                Ok(_) => "ok",
                Err(InvalidReason::WrongMagic) => "magic",
                Err(InvalidReason::SchemaSkew { .. }) => "schema",
                Err(InvalidReason::AnalyzerVersionSkew) => "version",
                Err(InvalidReason::KeyMismatch) => "key",
                Err(InvalidReason::LengthMismatch { .. }) => "length",
                Err(InvalidReason::PayloadDigestMismatch) => "digest",
                Err(other) => panic!("unexpected reason {other:?}"),
            };
            seen.insert(name);
        }
    }
    let expected = [
        "digest", "key", "length", "magic", "ok", "schema", "version",
    ];
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), expected);
}
