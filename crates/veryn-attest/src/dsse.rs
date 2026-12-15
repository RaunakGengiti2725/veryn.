//! The DSSE v1 envelope around the statement.
//!
//! # Wire format
//!
//! One JSON object, written compactly with members in this order:
//!
//! ```json
//! {
//!   "payload": "<Base64(SERIALIZED_BODY)>",
//!   "payloadType": "<PAYLOAD_TYPE>",
//!   "signatures": [ { "sig": "<Base64(SIGNATURE)>" } ]
//! }
//! ```
//!
//! - `payload` is the statement's canonical bytes, and `payloadType` is
//!   `application/vnd.in-toto+json` ([`PAYLOAD_TYPE`]), one of the two values in-toto
//!   allows for a JSON statement in a DSSE envelope.
//! - `SIGNATURE` is the 64-byte Ed25519 signature (RFC 8032, no context, no prehash)
//!   of `PAE(UTF8(PAYLOAD_TYPE), SERIALIZED_BODY)`. The payload type is signed too.
//! - `keyid` is optional in DSSE and never used for a security decision. This crate
//!   does not write it, and ignores it when reading. Some DSSE tooling expects one, so
//!   whether to write it is open.
//!
//! The pre-authentication encoding ([`pae`]):
//!
//! ```text
//! PAE(type, body) = "DSSEv1" + SP + LEN(type) + SP + type + SP + LEN(body) + SP + body
//! SP              = one ASCII space, 0x20
//! LEN(s)          = the byte length of s in ASCII decimal, with no leading zeros
//! ```
//!
//! Base64 is RFC 4648. Written: the standard alphabet (`+`, `/`) with `=` padding.
//! Read: the standard or the URL-safe alphabet (`-`, `_`), as DSSE requires of a
//! verifier, but not both in one string. Stricter than DSSE states: padding is
//! required, and the unused low bits of the last character must be zero, so one byte
//! string has one accepted spelling per alphabet.
//!
//! # Reading
//!
//! [`open`] follows the DSSE order: decode, verify the signature, and only then hand
//! the payload type and the very bytes that were verified to the caller. As DSSE
//! requires, unknown members are ignored. A repeated `payload`, `payloadType`,
//! `signatures`, `sig` or `keyid` is refused: two readers could disagree on which
//! one counts.
//!
//! An envelope may carry several signatures. It is accepted when at least one of them
//! is the presented key's signature; every `sig` must still decode.

use crate::key::{PublicKey, SigningKey};
use crate::object;
use serde::Deserialize;
use veryn_core::canon::to_compact_string;

/// `payloadType` of an in-toto statement serialised as JSON.
pub const PAYLOAD_TYPE: &str = "application/vnd.in-toto+json";

/// Largest envelope [`open`] reads. A record is under 2 KiB; the bound caps the work
/// (parsing, and one signature check per listed signature) an untrusted file can cause.
pub const MAX_ENVELOPE_BYTES: usize = 64 * 1024;

/// Why a record is not accepted. Each is a refusal: the record must be treated as
/// unverified, whatever it claims.
///
/// [`open`] returns the first five; the rest come from [`crate::verify`], in the order
/// listed, after the signature has been verified.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// Longer than [`MAX_ENVELOPE_BYTES`].
    #[error("envelope is larger than {MAX_ENVELOPE_BYTES} bytes")]
    TooLarge,
    /// Not JSON, not an envelope, cut short, or a member appears twice.
    #[error("envelope is malformed")]
    MalformedEnvelope,
    /// `payload` or a `sig` is not base64.
    #[error("envelope payload or signature is not valid base64")]
    BadBase64,
    /// `signatures` is empty.
    #[error("envelope carries no signature")]
    NoSignature,
    /// No signature in the envelope is the presented key's signature of this payload
    /// and payload type.
    #[error("no signature verifies under the presented key")]
    BadSignature,
    /// Signed, but as something other than an in-toto JSON statement.
    #[error("payload type is not {PAYLOAD_TYPE}")]
    WrongPayloadType,
    /// Signed, but the payload is not a statement this crate writes.
    #[error(transparent)]
    Statement(#[from] crate::StatementError),
    /// A valid record of a check over a different tree.
    #[error("record is for a different tree")]
    TreeMismatch,
    /// A valid record of a check under a different policy.
    #[error("record is for a different policy")]
    PolicyMismatch,
    /// A valid record of a check that produced a different report.
    #[error("record is for a different report")]
    ReportMismatch,
    /// A valid record of a check run by someone other than the builder the caller named.
    #[error("record is from a different builder")]
    BuilderMismatch,
}

/// DSSE pre-authentication encoding: the bytes that are signed.
pub fn pae(payload_type: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "DSSEv1 {} {payload_type} {} ",
        payload_type.len(),
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    out
}

/// Signs `body` as `payload_type` and returns the envelope: compact JSON, no trailing
/// newline. The same inputs give the same bytes.
pub fn seal(payload_type: &str, body: &[u8], key: &SigningKey) -> String {
    let payload = base64_encode(body);
    let signature = base64_encode(&key.sign(&pae(payload_type, body)));
    to_compact_string(&object(|members| {
        members.field("payload", &payload);
        members.field("payloadType", payload_type);
        members.field(
            "signatures",
            &[object(|members| members.field("sig", &signature))][..],
        );
    }))
}

/// Reads `T` from a JSON object only. A derived `Deserialize` for a struct also takes
/// an array of the fields in order, which is not an envelope.
struct ObjectOnly<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for ObjectOnly<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor<T>(std::marker::PhantomData<T>);

        impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Visitor<T> {
            type Value = T;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON object")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
                T::deserialize(serde::de::value::MapAccessDeserializer::new(map))
            }
        }

        deserializer
            .deserialize_map(Visitor(std::marker::PhantomData))
            .map(Self)
    }
}

#[derive(Deserialize)]
struct Envelope {
    payload: String,
    #[serde(rename = "payloadType")]
    payload_type: String,
    signatures: Vec<ObjectOnly<Signature>>,
}

#[derive(Deserialize)]
struct Signature {
    sig: String,
    // Never used. Named so that a repeated `keyid` is refused like any other repeat.
    #[serde(default, rename = "keyid")]
    _keyid: Option<String>,
}

/// Verifies an envelope and returns its payload type and payload bytes.
///
/// The payload type is authenticated but not yet judged: the caller must check it
/// before interpreting the bytes.
pub fn open(envelope: &[u8], key: &PublicKey) -> Result<(String, Vec<u8>), Refusal> {
    if envelope.len() > MAX_ENVELOPE_BYTES {
        return Err(Refusal::TooLarge);
    }
    let ObjectOnly(envelope): ObjectOnly<Envelope> =
        serde_json::from_slice(envelope).map_err(|_| Refusal::MalformedEnvelope)?;
    let body = base64_decode(&envelope.payload).ok_or(Refusal::BadBase64)?;
    if envelope.signatures.is_empty() {
        return Err(Refusal::NoSignature);
    }
    let message = pae(&envelope.payload_type, &body);
    let mut verified = false;
    // No early exit: an undecodable `sig` refuses the envelope wherever it sits.
    for ObjectOnly(signature) in &envelope.signatures {
        let signature = base64_decode(&signature.sig).ok_or(Refusal::BadBase64)?;
        verified |= key.verifies(&message, &signature);
    }
    if !verified {
        return Err(Refusal::BadSignature);
    }
    Ok((envelope.payload_type, body))
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let group = chunk
            .iter()
            .fold(0_u32, |group, byte| (group << 8) | u32::from(*byte))
            << (8 * (3 - chunk.len()));
        for position in 0..4 {
            out.push(if position <= chunk.len() {
                char::from(ALPHABET[(group >> (18 - 6 * position)) as usize & 63])
            } else {
                '='
            });
        }
    }
    out
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let digits = text.trim_end_matches('=');
    if !text.len().is_multiple_of(4) || text.len() - digits.len() > 2 {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut pending, mut bits) = (0_u32, 0_u32);
    let mut alphabet = None;
    for digit in digits.bytes() {
        let value = match digit {
            b'A'..=b'Z' => digit - b'A',
            b'a'..=b'z' => digit - b'a' + 26,
            b'0'..=b'9' => digit - b'0' + 52,
            b'+' | b'/' | b'-' | b'_' => {
                // The first of these digits picks the alphabet for the whole string.
                let url_safe = matches!(digit, b'-' | b'_');
                if *alphabet.get_or_insert(url_safe) != url_safe {
                    return None;
                }
                if matches!(digit, b'+' | b'-') { 62 } else { 63 }
            }
            _ => return None,
        };
        pending = (pending << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((pending >> bits) as u8);
            pending &= (1 << bits) - 1;
        }
    }
    // What is left are the unused low bits of the last digit.
    (pending == 0).then_some(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::key::tests::test_key;
    use crate::statement::tests::VECTOR;
    use proptest::prelude::*;

    /// Base64 of [`VECTOR`], computed with Python's `base64.b64encode`.
    const VECTOR_PAYLOAD: &str = concat!(
        "eyJfdHlwZSI6Imh0dHBzOi8vaW4tdG90by5pby9TdGF0ZW1lbnQvdjEiLCJzdWJqZWN0IjpbeyJuYW1l",
        "IjoidHJlZSIsImRpZ2VzdCI6eyJibGFrZTMiOiIxMTExMTExMTExMTExMTExMTExMTExMTExMTExMTEx",
        "MTExMTExMTExMTExMTExMTExMTExMTExMTExMTExMTExIn19XSwicHJlZGljYXRlVHlwZSI6Imh0dHBz",
        "Oi8vc2xzYS5kZXYvcHJvdmVuYW5jZS92MSIsInByZWRpY2F0ZSI6eyJidWlsZERlZmluaXRpb24iOnsi",
        "YnVpbGRUeXBlIjoiaHR0cHM6Ly9naXRodWIuY29tL1JhdW5ha0dlbmdpdGkyNzI1L3ZlcnluLi9hdHRl",
        "c3QvY2hlY2svdjEiLCJleHRlcm5hbFBhcmFtZXRlcnMiOnsicG9saWN5Ijp7ImRpZ2VzdCI6eyJibGFr",
        "ZTMiOiIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIy",
        "MjIyMjIyMjIyIn19fX0sInJ1bkRldGFpbHMiOnsiYnVpbGRlciI6eyJpZCI6Imh0dHBzOi8vZXhhbXBs",
        "ZS5jb20vY2kifSwiYnlwcm9kdWN0cyI6W3sibmFtZSI6InJlcG9ydCIsImRpZ2VzdCI6eyJibGFrZTMi",
        "OiIzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMz",
        "MzMzMzMzIn19XX19fQ==",
    );

    /// Signature of `PAE(PAYLOAD_TYPE, VECTOR)` under the RFC 8032 TEST 1 key, computed
    /// with the reference Python code of RFC 8032 section 6, not with this crate.
    const VECTOR_SIGNATURE: &str =
        "J7t9hv+qIoaFCmU47CEdavvZne66PfDJSOYfZcuRqx4P4jKmtO1mzofB3sIugDTunaiFwZn2jyJOrIOFqmEWCQ==";

    pub(crate) fn vector_envelope() -> String {
        format!(
            r#"{{"payload":"{VECTOR_PAYLOAD}","payloadType":"application/vnd.in-toto+json","signatures":[{{"sig":"{VECTOR_SIGNATURE}"}}]}}"#
        )
    }

    #[test]
    fn pae_matches_the_dsse_specification_example() {
        // The example in the "Test Vectors" section of the DSSE protocol document.
        assert_eq!(
            pae("http://example.com/HelloWorld", b"hello world"),
            b"DSSEv1 29 http://example.com/HelloWorld 11 hello world"
        );
        // Lengths are counted in bytes, and an empty part has length 0.
        assert_eq!(pae("", b""), b"DSSEv1 0  0 ");
        assert_eq!(
            pae("\u{e9}", "\u{20ac}".as_bytes()),
            "DSSEv1 2 \u{e9} 3 \u{20ac}".as_bytes()
        );
    }

    #[test]
    fn pae_of_the_statement_vector() {
        // 28 and 613 were counted outside this crate (`wc -c`).
        let expected = format!("DSSEv1 28 application/vnd.in-toto+json 613 {VECTOR}");
        assert_eq!(pae(PAYLOAD_TYPE, VECTOR.as_bytes()), expected.as_bytes());
    }

    #[test]
    fn base64_matches_rfc4648_vectors() {
        // RFC 4648 section 10.
        for (plain, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64_encode(plain.as_bytes()), encoded);
            assert_eq!(base64_decode(encoded).unwrap(), plain.as_bytes());
        }
        // The DSSE specification's example payload.
        assert_eq!(base64_encode(b"hello world"), "aGVsbG8gd29ybGQ=");
        // Both alphabets are read; the standard one is written.
        assert_eq!(base64_encode(&[0xfb, 0xff, 0xbf]), "+/+/");
        assert_eq!(base64_decode("+/+/").unwrap(), [0xfb, 0xff, 0xbf]);
        assert_eq!(base64_decode("-_-_").unwrap(), [0xfb, 0xff, 0xbf]);
    }

    #[test]
    fn base64_refuses_malformed_text() {
        for bad in [
            "Zg",
            "Zg=",
            "Zm8",
            "Z",
            "Z===",
            "====",
            "=Zg=",
            "Zg==Zg==",
            "Zm9v\n",
            " Zm9v",
            "Zm9*",
            "Zm9\u{e9}",
            // Both alphabets in one string.
            "+_+_",
            "-/-/",
            "-_+/",
            // Unused low bits set: `Zh==` would also decode to "f".
            "Zh==",
            "Zm9=",
        ] {
            assert_eq!(base64_decode(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn seals_the_literal_envelope() {
        let sealed = seal(PAYLOAD_TYPE, VECTOR.as_bytes(), &test_key(0));
        assert_eq!(sealed, vector_envelope());
        assert_eq!(sealed, seal(PAYLOAD_TYPE, VECTOR.as_bytes(), &test_key(0)));
    }

    #[test]
    fn opens_the_literal_envelope() {
        let (payload_type, body) =
            open(vector_envelope().as_bytes(), &test_key(0).public_key()).unwrap();
        assert_eq!(payload_type, PAYLOAD_TYPE);
        assert_eq!(body, VECTOR.as_bytes());
    }

    fn refusal(envelope: &str) -> Refusal {
        open(envelope.as_bytes(), &test_key(0).public_key()).unwrap_err()
    }

    #[test]
    fn opens_what_other_dsse_writers_produce() {
        let key = test_key(0).public_key();
        let signature = base64_encode(&test_key(0).sign(&pae("t", b"\xfb\xff")));
        // URL-safe base64, a keyid, whitespace, an unknown member, and a second
        // signature that is someone else's.
        let other = base64_encode(&test_key(1).sign(&pae("t", b"\xfb\xff")));
        let envelope = format!(
            r#" {{ "signatures": [ {{"keyid": "k", "sig": "{other}"}}, {{"sig": "{}", "keyid": null}} ],
                "payloadType": "t", "extra": [1, {{}}], "payload": "-_8=" }} "#,
            signature.replace('+', "-").replace('/', "_")
        );
        assert_eq!(
            open(envelope.as_bytes(), &key).unwrap(),
            ("t".to_owned(), vec![0xfb, 0xff])
        );
    }

    #[test]
    fn a_valid_signature_counts_wherever_it_sits() {
        let ours = base64_encode(&test_key(0).sign(&pae("t", b"x")));
        let theirs = base64_encode(&test_key(1).sign(&pae("t", b"x")));
        for (first, second) in [(&ours, &theirs), (&theirs, &ours)] {
            let envelope = format!(
                r#"{{"payload":"eA==","payloadType":"t","signatures":[{{"sig":"{first}"}},{{"sig":"{second}"}}]}}"#
            );
            assert!(open(envelope.as_bytes(), &test_key(0).public_key()).is_ok());
        }
    }

    #[test]
    fn a_wrong_key_or_changed_content_is_refused() {
        let envelope = vector_envelope();
        assert_eq!(
            open(envelope.as_bytes(), &test_key(1).public_key()),
            Err(Refusal::BadSignature)
        );
        // Another payload: tree 0x11... becomes 0x21....
        let tampered = seal(
            PAYLOAD_TYPE,
            VECTOR.replacen("\"1111", "\"2111", 1).as_bytes(),
            &test_key(1),
        );
        let payload = tampered.split('"').nth(3).unwrap();
        assert_eq!(
            refusal(&envelope.replace(VECTOR_PAYLOAD, payload)),
            Refusal::BadSignature
        );
        // The payload type is signed.
        assert_eq!(
            refusal(&envelope.replace("in-toto+json", "in-toto+cbor")),
            Refusal::BadSignature
        );
        // Someone else's signature, a short signature, an empty one.
        let other = seal(PAYLOAD_TYPE, VECTOR.as_bytes(), &test_key(1));
        assert_eq!(refusal(&other), Refusal::BadSignature);
        assert_eq!(
            refusal(&envelope.replace(VECTOR_SIGNATURE, "AAAA")),
            Refusal::BadSignature
        );
        assert_eq!(
            refusal(&envelope.replace(VECTOR_SIGNATURE, "")),
            Refusal::BadSignature
        );
    }

    #[test]
    fn malformed_envelopes_are_refused() {
        let envelope = vector_envelope();
        let signature = format!(r#"{{"sig":"{VECTOR_SIGNATURE}"}}"#);
        for (bad, expected) in [
            (String::new(), Refusal::MalformedEnvelope),
            ("null".to_owned(), Refusal::MalformedEnvelope),
            ("[]".to_owned(), Refusal::MalformedEnvelope),
            ("{}".to_owned(), Refusal::MalformedEnvelope),
            // Cut short, and trailing data.
            (
                envelope[..envelope.len() - 1].to_owned(),
                Refusal::MalformedEnvelope,
            ),
            (
                envelope[..envelope.len() / 2].to_owned(),
                Refusal::MalformedEnvelope,
            ),
            (format!("{envelope}{envelope}"), Refusal::MalformedEnvelope),
            // A missing or mistyped member.
            (
                envelope.replace("\"payloadType\"", "\"payloadtype\""),
                Refusal::MalformedEnvelope,
            ),
            (
                envelope.replace(&format!("[{signature}]"), &signature),
                Refusal::MalformedEnvelope,
            ),
            (
                envelope.replace(&format!("[{signature}]"), "[{}]"),
                Refusal::MalformedEnvelope,
            ),
            (
                envelope.replace(&signature, "{\"sig\":7}"),
                Refusal::MalformedEnvelope,
            ),
            // Arrays standing in for the envelope or for a signature object.
            (
                format!(r#"["{VECTOR_PAYLOAD}","application/vnd.in-toto+json",[{signature}]]"#),
                Refusal::MalformedEnvelope,
            ),
            (
                envelope.replace(&signature, &format!(r#"["{VECTOR_SIGNATURE}"]"#)),
                Refusal::MalformedEnvelope,
            ),
            // Repeated members.
            (
                envelope.replace("\"payloadType\"", "\"payload\":\"\",\"payloadType\""),
                Refusal::MalformedEnvelope,
            ),
            (
                envelope.replace("\"signatures\"", "\"payloadType\":\"x\",\"signatures\""),
                Refusal::MalformedEnvelope,
            ),
            (
                envelope.replace("\"signatures\"", "\"signatures\":[],\"signatures\""),
                Refusal::MalformedEnvelope,
            ),
            (
                envelope.replace("{\"sig\"", "{\"sig\":\"\",\"sig\""),
                Refusal::MalformedEnvelope,
            ),
            (
                envelope.replace("{\"sig\"", "{\"keyid\":\"a\",\"keyid\":\"b\",\"sig\""),
                Refusal::MalformedEnvelope,
            ),
            // Base64 that does not decode, in the payload or in any signature.
            (
                envelope.replace("\"payload\":\"", "\"payload\":\"*"),
                Refusal::BadBase64,
            ),
            (
                envelope.replace(VECTOR_SIGNATURE, "not base64"),
                Refusal::BadBase64,
            ),
            (
                envelope.replace(&signature, &format!("{signature},{{\"sig\":\"A\"}}")),
                Refusal::BadBase64,
            ),
            (envelope.replace(&signature, ""), Refusal::NoSignature),
        ] {
            assert_eq!(refusal(&bad), expected, "{bad}");
        }
    }

    #[test]
    fn an_oversized_envelope_is_refused_before_it_is_read() {
        let padded = format!("{}{}", vector_envelope(), " ".repeat(MAX_ENVELOPE_BYTES));
        assert_eq!(refusal(&padded), Refusal::TooLarge);
        let fits = &padded[..MAX_ENVELOPE_BYTES];
        assert!(open(fits.as_bytes(), &test_key(0).public_key()).is_ok());
    }

    proptest! {
        #[test]
        fn base64_round_trips(bytes in proptest::collection::vec(any::<u8>(), 0..64)) {
            prop_assert_eq!(base64_decode(&base64_encode(&bytes)), Some(bytes));
        }

        #[test]
        fn arbitrary_bytes_never_open(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
            prop_assert!(open(&bytes, &test_key(0).public_key()).is_err());
        }

        #[test]
        fn arbitrary_envelope_members_never_panic(payload in ".{0,40}", sig in ".{0,100}") {
            let envelope = to_compact_string(&object(|members| {
                members.field("payload", &payload);
                members.field("payloadType", PAYLOAD_TYPE);
                members.field("signatures", &[object(|members| members.field("sig", &sig))][..]);
            }));
            prop_assert!(open(envelope.as_bytes(), &test_key(0).public_key()).is_err());
        }

        #[test]
        fn any_one_byte_change_is_refused(index in any::<prop::sample::Index>(), byte in any::<u8>()) {
            let mut envelope = vector_envelope().into_bytes();
            let index = index.index(envelope.len());
            prop_assume!(envelope[index] != byte);
            // The one change that keeps the meaning: the other alphabet's spelling of
            // the same base64 digit.
            prop_assume!(!matches!((envelope[index], byte), (b'+', b'-') | (b'/', b'_')));
            envelope[index] = byte;
            prop_assert!(open(&envelope, &test_key(0).public_key()).is_err());
        }
    }
}
