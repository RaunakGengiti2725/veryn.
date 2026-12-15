//! The statement: what gets signed.
//!
//! # Wire format
//!
//! An in-toto Statement v1 with a SLSA provenance v1 predicate, written by
//! [`veryn_core::canon`] in compact form (no whitespace, no trailing newline, members
//! in exactly this order):
//!
//! ```json
//! {
//!   "_type": "https://in-toto.io/Statement/v1",
//!   "subject": [
//!     { "name": "tree", "digest": { "blake3": "<64 lowercase hex>" } }
//!   ],
//!   "predicateType": "https://slsa.dev/provenance/v1",
//!   "predicate": {
//!     "buildDefinition": {
//!       "buildType": "<BUILD_TYPE>",
//!       "externalParameters": {
//!         "policy": { "digest": { "blake3": "<64 lowercase hex>" } }
//!       }
//!     },
//!     "runDetails": {
//!       "builder": { "id": "<builder id>" },
//!       "byproducts": [
//!         { "name": "report", "digest": { "blake3": "<64 lowercase hex>" } }
//!       ]
//!     }
//!   }
//! }
//! ```
//!
//! Why each value sits where it does:
//! - **`subject`** is what the statement is about: the tree that was checked. in-toto
//!   requires `digest` on every subject and matches subjects by digest alone.
//! - **`externalParameters.policy`** is the one input the caller controls. SLSA requires
//!   `buildType` and `externalParameters`; a verifier is expected to check both.
//! - **`byproducts`** holds the report: an output of the run that is not the subject.
//! - **`builder.id`** is required by SLSA and names who ran the check. It is the only
//!   free text in the statement.
//!
//! Every optional SLSA field is left out. In particular there is no `metadata`
//! (`invocationId`, `startedOn`, `finishedOn`): the same inputs must give the same bytes.
//!
//! # Digests
//!
//! in-toto's DigestSet maps an algorithm name to a string. Its list of named algorithms
//! has no entry for BLAKE3, so `blake3` here is this crate's own name, with the value
//! encoded as the spec asks of every algorithm it does name: lowercase hex. The value
//! is the 32 bytes of a veryn. [`ContentDigest`], that is, its `b3:` text without the
//! prefix. Some veryn. digests are BLAKE3 in key-derivation mode rather than a plain
//! hash of a file, so a third party cannot recompute one with `b3sum` alone; it can
//! only compare it with a digest veryn. gave it.
//!
//! # Strictness
//!
//! in-toto tells consumers to ignore fields they do not recognise. [`Statement::parse`]
//! is deliberately narrower: it accepts only the exact bytes [`Statement::to_bytes`]
//! writes. Anything else (extra or repeated members, another member order, whitespace,
//! another escape for the same character) is refused, so no part of a signed payload is
//! ever left uninterpreted.

use serde_json::Value;
use veryn_core::canon::{ObjectWriter, ToCanonical, ValueWriter, Written, to_compact_string};
use veryn_core::id::ContentDigest;

/// `_type` of an in-toto Statement v1.
pub const STATEMENT_TYPE: &str = "https://in-toto.io/Statement/v1";
/// `predicateType` of SLSA provenance v1.
pub const PREDICATE_TYPE: &str = "https://slsa.dev/provenance/v1";
/// `buildType`: names this statement layout. A change to the layout needs a new value.
pub const BUILD_TYPE: &str = "https://github.com/RaunakGengiti2725/veryn./attest/check/v1";
/// DigestSet key under which every digest is written.
pub const DIGEST_ALGORITHM: &str = "blake3";

/// Why bytes are not a statement, or a statement cannot be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StatementError {
    /// SLSA requires `builder.id`, and treats empty the same as unset.
    #[error("builder id is empty")]
    EmptyBuilderId,
    /// Not JSON, or a value the statement needs is missing or has the wrong form.
    #[error("statement is malformed")]
    Malformed,
    /// Readable, but not byte-for-byte what this crate writes for the same values.
    #[error("statement is not in canonical form")]
    NonCanonical,
}

/// One check: which tree, under which policy, with which report, run by whom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    tree: ContentDigest,
    policy: ContentDigest,
    report: ContentDigest,
    builder_id: String,
}

impl Statement {
    /// Builds a statement. `builder_id` names who ran the check (SLSA asks for a URI;
    /// only emptiness is checked here).
    pub fn new(
        tree: ContentDigest,
        policy: ContentDigest,
        report: ContentDigest,
        builder_id: &str,
    ) -> Result<Self, StatementError> {
        if builder_id.is_empty() {
            return Err(StatementError::EmptyBuilderId);
        }
        Ok(Self {
            tree,
            policy,
            report,
            builder_id: builder_id.to_owned(),
        })
    }

    /// Digest of the tree that was checked.
    pub fn tree(&self) -> &ContentDigest {
        &self.tree
    }

    /// Digest of the policy the tree was checked under.
    pub fn policy(&self) -> &ContentDigest {
        &self.policy
    }

    /// Digest of the report the check produced.
    pub fn report(&self) -> &ContentDigest {
        &self.report
    }

    /// Who ran the check.
    pub fn builder_id(&self) -> &str {
        &self.builder_id
    }

    /// The canonical bytes: the exact payload that is signed.
    pub fn to_bytes(&self) -> Vec<u8> {
        to_compact_string(self).into_bytes()
    }

    /// Reads a statement, accepting only the bytes [`Statement::to_bytes`] would write.
    ///
    /// The caller bounds the input size.
    pub fn parse(bytes: &[u8]) -> Result<Self, StatementError> {
        let value: Value = serde_json::from_slice(bytes).map_err(|_| StatementError::Malformed)?;
        let text = |pointer: &str| {
            value
                .pointer(pointer)
                .and_then(Value::as_str)
                .ok_or(StatementError::Malformed)
        };
        let digest = |pointer: &str| {
            format!("b3:{}", text(pointer)?)
                .parse::<ContentDigest>()
                .map_err(|_| StatementError::Malformed)
        };
        let statement = Self::new(
            digest("/subject/0/digest/blake3")?,
            digest("/predicate/buildDefinition/externalParameters/policy/digest/blake3")?,
            digest("/predicate/runDetails/byproducts/0/digest/blake3")?,
            text("/predicate/runDetails/builder/id")?,
        )?;
        // Everything not read above (the type URIs, member order, extra or repeated
        // members, spacing) is checked here in one step.
        if statement.to_bytes() != bytes {
            return Err(StatementError::NonCanonical);
        }
        Ok(statement)
    }
}

/// A JSON object whose members are written by a closure, in the closure's order.
struct Object<F>(F);

impl<F: Fn(&mut ObjectWriter<'_>)> ToCanonical for Object<F> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|members| (self.0)(members))
    }
}

fn object<F: Fn(&mut ObjectWriter<'_>)>(fill: F) -> Object<F> {
    Object(fill)
}

fn digest_set(digest: &ContentDigest) -> impl ToCanonical {
    let hex = crate::hex(digest.as_bytes());
    object(move |members| members.field(DIGEST_ALGORITHM, &hex))
}

fn named(name: &'static str, digest: &ContentDigest) -> impl ToCanonical {
    let digest = digest_set(digest);
    object(move |members| {
        members.field("name", name);
        members.field("digest", &digest);
    })
}

impl ToCanonical for Statement {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|members| {
            members.field("_type", STATEMENT_TYPE);
            members.field("subject", &[named("tree", &self.tree)][..]);
            members.field("predicateType", PREDICATE_TYPE);
            members.field(
                "predicate",
                &object(|members| {
                    members.field(
                        "buildDefinition",
                        &object(|members| {
                            members.field("buildType", BUILD_TYPE);
                            members.field(
                                "externalParameters",
                                &object(|members| {
                                    members.field(
                                        "policy",
                                        &object(|members| {
                                            members.field("digest", &digest_set(&self.policy));
                                        }),
                                    );
                                }),
                            );
                        }),
                    );
                    members.field(
                        "runDetails",
                        &object(|members| {
                            members.field(
                                "builder",
                                &object(|members| members.field("id", &self.builder_id)),
                            );
                            members.field("byproducts", &[named("report", &self.report)][..]);
                        }),
                    );
                }),
            );
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Written out by hand from the layout in the module documentation, not produced by
    /// the writer under test. Tree is 32 bytes of 0x11, policy 0x22, report 0x33.
    pub(crate) const VECTOR: &str = concat!(
        r#"{"_type":"https://in-toto.io/Statement/v1","#,
        r#""subject":[{"name":"tree","digest":{"blake3":"#,
        r#""1111111111111111111111111111111111111111111111111111111111111111"}}],"#,
        r#""predicateType":"https://slsa.dev/provenance/v1","#,
        r#""predicate":{"buildDefinition":{"#,
        r#""buildType":"https://github.com/RaunakGengiti2725/veryn./attest/check/v1","#,
        r#""externalParameters":{"policy":{"digest":{"blake3":"#,
        r#""2222222222222222222222222222222222222222222222222222222222222222"}}}},"#,
        r#""runDetails":{"builder":{"id":"https://example.com/ci"},"#,
        r#""byproducts":[{"name":"report","digest":{"blake3":"#,
        r#""3333333333333333333333333333333333333333333333333333333333333333"}}]}}}"#,
    );

    pub(crate) fn digest(byte: u8) -> ContentDigest {
        ContentDigest::from_bytes([byte; 32])
    }

    pub(crate) fn vector() -> Statement {
        Statement::new(
            digest(0x11),
            digest(0x22),
            digest(0x33),
            "https://example.com/ci",
        )
        .unwrap()
    }

    #[test]
    fn writes_the_literal_vector() {
        assert_eq!(String::from_utf8(vector().to_bytes()).unwrap(), VECTOR);
        // Same inputs, same bytes.
        assert_eq!(vector().to_bytes(), vector().to_bytes());
    }

    #[test]
    fn the_vector_is_a_statement_with_the_fields_the_specs_name() {
        let value: Value = serde_json::from_str(VECTOR).unwrap();
        assert_eq!(value["_type"], "https://in-toto.io/Statement/v1");
        assert_eq!(value["predicateType"], "https://slsa.dev/provenance/v1");
        assert_eq!(value["subject"].as_array().unwrap().len(), 1);
        assert!(value["subject"][0]["digest"].is_object());
        let predicate = &value["predicate"];
        assert!(predicate["buildDefinition"]["buildType"].is_string());
        assert!(predicate["buildDefinition"]["externalParameters"].is_object());
        assert!(predicate["runDetails"]["builder"]["id"].is_string());
    }

    #[test]
    fn parses_what_it_writes() {
        let parsed = Statement::parse(VECTOR.as_bytes()).unwrap();
        assert_eq!(parsed, vector());
        assert_eq!(parsed.tree(), &digest(0x11));
        assert_eq!(parsed.policy(), &digest(0x22));
        assert_eq!(parsed.report(), &digest(0x33));
        assert_eq!(parsed.builder_id(), "https://example.com/ci");
    }

    #[test]
    fn a_builder_id_needing_escapes_round_trips() {
        let statement =
            Statement::new(digest(1), digest(2), digest(3), "a\"b\\c\n\u{1}\u{e9}/").unwrap();
        assert_eq!(Statement::parse(&statement.to_bytes()).unwrap(), statement);
    }

    #[test]
    fn an_empty_builder_id_is_refused() {
        assert_eq!(
            Statement::new(digest(1), digest(2), digest(3), ""),
            Err(StatementError::EmptyBuilderId)
        );
        let empty = VECTOR.replace("https://example.com/ci", "");
        assert_eq!(
            Statement::parse(empty.as_bytes()),
            Err(StatementError::EmptyBuilderId)
        );
    }

    #[test]
    fn malformed_statements_are_refused() {
        for bad in [
            String::new(),
            "not json".to_owned(),
            "[]".to_owned(),
            "{}".to_owned(),
            // Truncated.
            VECTOR[..VECTOR.len() - 1].to_owned(),
            // Uppercase hex, short hex, a `b3:` prefix inside the value.
            VECTOR.replace(&"1".repeat(64), &"A".repeat(64)),
            VECTOR.replace(&"1".repeat(64), &"1".repeat(63)),
            VECTOR.replace(&"1".repeat(64), &format!("b3:{}", "1".repeat(61))),
            // A digest that is not a string, a missing subject, a missing report.
            VECTOR.replace(&format!("\"{}\"", "2".repeat(64)), "7"),
            VECTOR.replace(r#"{"name":"tree","#, r#"{"name":"tree","x":{"#),
            VECTOR.replace("byproducts", "byproduct"),
            VECTOR.replace(r#""id":"https://example.com/ci""#, r#""id":null"#),
        ] {
            assert_eq!(
                Statement::parse(bad.as_bytes()),
                Err(StatementError::Malformed),
                "{bad}"
            );
        }
    }

    #[test]
    fn readable_but_different_bytes_are_refused() {
        for other in [
            // Whitespace, a trailing newline.
            VECTOR.replace("\"subject\":", "\"subject\": "),
            format!("{VECTOR}\n"),
            // Another statement type, predicate type, build type, subject name.
            VECTOR.replace("Statement/v1", "Statement/v0.1"),
            VECTOR.replace("provenance/v1", "provenance/v0.2"),
            VECTOR.replace("check/v1", "check/v2"),
            VECTOR.replace("\"tree\"", "\"_\""),
            // An extra member, a repeated member (the last one wins in the reader).
            VECTOR.replace("\"runDetails\":{", "\"runDetails\":{\"metadata\":{},"),
            VECTOR.replace(
                "\"predicateType\"",
                "\"_type\":\"https://in-toto.io/Statement/v1\",\"predicateType\"",
            ),
            // A second subject.
            VECTOR.replace("}}],\"predicateType\"", "}},{}],\"predicateType\""),
            // Another escape for the same text.
            VECTOR.replace("example.com/ci", "example.com\\/ci"),
        ] {
            assert_eq!(
                Statement::parse(other.as_bytes()),
                Err(StatementError::NonCanonical),
                "{other}"
            );
        }
    }

    proptest! {
        #[test]
        fn arbitrary_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
            if let Ok(statement) = Statement::parse(&bytes) {
                prop_assert_eq!(statement.to_bytes(), bytes);
            }
        }

        #[test]
        fn any_statement_round_trips(
            tree in any::<[u8; 32]>(),
            policy in any::<[u8; 32]>(),
            report in any::<[u8; 32]>(),
            builder_id in ".+",
        ) {
            let statement = Statement::new(
                ContentDigest::from_bytes(tree),
                ContentDigest::from_bytes(policy),
                ContentDigest::from_bytes(report),
                &builder_id,
            )
            .unwrap();
            prop_assert_eq!(Statement::parse(&statement.to_bytes()).unwrap(), statement);
        }
    }
}
