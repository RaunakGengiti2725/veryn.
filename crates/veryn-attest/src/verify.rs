//! Writing a record and deciding whether to accept one.

use crate::dsse::{self, PAYLOAD_TYPE, Refusal};
use crate::key::{PublicKey, SigningKey};
use crate::statement::Statement;
use veryn_core::id::ContentDigest;

/// What the caller holds and the record must be about.
///
/// The tree is always required: a record that is valid but about another tree says
/// nothing about this one. Policy and report are compared when the caller has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Expected<'a> {
    /// Digest of the tree the caller is asking about.
    pub tree: ContentDigest,
    /// Digest of the policy the check must have run under, if the caller pins one.
    pub policy: Option<ContentDigest>,
    /// Digest of the report the check must have produced, if the caller pins one.
    pub report: Option<ContentDigest>,
    /// Who must have run the check, if the caller pins one. With `None` nothing about
    /// the builder is checked: the caller must compare [`Statement::builder_id`] of
    /// the returned statement itself before trusting who ran the check.
    pub builder: Option<&'a str>,
}

/// Signs `statement` and returns the record: a DSSE envelope as compact JSON with no
/// trailing newline. The same statement and key always give the same bytes.
pub fn sign(statement: &Statement, key: &SigningKey) -> String {
    dsse::seal(PAYLOAD_TYPE, &statement.to_bytes(), key)
}

/// Accepts `record` only if all of this holds, checked in this order:
///
/// 1. it is a DSSE envelope with a signature by `key` ([`dsse::open`]);
/// 2. its signed payload type is [`PAYLOAD_TYPE`];
/// 3. its payload is exactly a statement this crate writes ([`Statement::parse`]);
/// 4. the statement's tree digest equals `expected.tree`, and its policy digest, report
///    digest and builder equal `expected.policy`, `expected.report` and
///    `expected.builder` where those are given.
///
/// Returns the verified statement. On any refusal nothing from the record is returned,
/// so unverified content cannot be mistaken for verified.
pub fn verify(
    record: &[u8],
    key: &PublicKey,
    expected: &Expected<'_>,
) -> Result<Statement, Refusal> {
    let (payload_type, body) = dsse::open(record, key)?;
    if payload_type != PAYLOAD_TYPE {
        return Err(Refusal::WrongPayloadType);
    }
    let statement = Statement::parse(&body)?;
    if *statement.tree() != expected.tree {
        return Err(Refusal::TreeMismatch);
    }
    if expected
        .policy
        .is_some_and(|policy| policy != *statement.policy())
    {
        return Err(Refusal::PolicyMismatch);
    }
    if expected
        .report
        .is_some_and(|report| report != *statement.report())
    {
        return Err(Refusal::ReportMismatch);
    }
    if expected
        .builder
        .is_some_and(|builder| builder != statement.builder_id())
    {
        return Err(Refusal::BuilderMismatch);
    }
    Ok(statement)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StatementError;
    use crate::dsse::tests::vector_envelope;
    use crate::key::tests::test_key;
    use crate::statement::tests::{VECTOR, digest, vector};
    use proptest::prelude::*;
    use veryn_core::id::ContentDigest;

    fn tree_only() -> Expected<'static> {
        Expected {
            tree: digest(0x11),
            policy: None,
            report: None,
            builder: None,
        }
    }

    fn all_three() -> Expected<'static> {
        Expected {
            tree: digest(0x11),
            policy: Some(digest(0x22)),
            report: Some(digest(0x33)),
            builder: None,
        }
    }

    fn check(record: &str, expected: &Expected) -> Result<Statement, Refusal> {
        verify(record.as_bytes(), &test_key(0).public_key(), expected)
    }

    #[test]
    fn sign_writes_the_literal_record() {
        assert_eq!(sign(&vector(), &test_key(0)), vector_envelope());
    }

    #[test]
    fn a_record_for_the_presented_digests_verifies() {
        let record = sign(&vector(), &test_key(0));
        assert_eq!(check(&record, &tree_only()), Ok(vector()));
        assert_eq!(check(&record, &all_three()), Ok(vector()));
        // A trailing newline around the envelope is not part of what is signed.
        assert_eq!(check(&format!("{record}\n"), &all_three()), Ok(vector()));
    }

    #[test]
    fn a_record_for_other_digests_is_refused() {
        let record = sign(&vector(), &test_key(0));
        for (expected, refusal) in [
            (
                Expected {
                    tree: digest(0x12),
                    ..all_three()
                },
                Refusal::TreeMismatch,
            ),
            (
                Expected {
                    policy: Some(digest(0x11)),
                    ..all_three()
                },
                Refusal::PolicyMismatch,
            ),
            (
                Expected {
                    report: Some(digest(0x11)),
                    ..all_three()
                },
                Refusal::ReportMismatch,
            ),
            // The digests are bound to their roles: swapping two is a mismatch.
            (
                Expected {
                    tree: digest(0x22),
                    policy: Some(digest(0x11)),
                    report: None,
                    builder: None,
                },
                Refusal::TreeMismatch,
            ),
            (
                Expected {
                    tree: digest(0x11),
                    policy: Some(digest(0x33)),
                    report: Some(digest(0x22)),
                    builder: None,
                },
                Refusal::PolicyMismatch,
            ),
        ] {
            assert_eq!(check(&record, &expected), Err(refusal));
        }
    }

    #[test]
    fn the_builder_is_compared_when_the_caller_names_one() {
        let record = sign(&vector(), &test_key(0));
        let named = |builder| Expected {
            builder: Some(builder),
            ..all_three()
        };
        assert_eq!(
            check(&record, &named("https://example.com/ci")),
            Ok(vector())
        );
        for other in [
            "https://example.com/ci/",
            "https://example.com/CI",
            "ci",
            "",
        ] {
            assert_eq!(
                check(&record, &named(other)),
                Err(Refusal::BuilderMismatch),
                "{other}"
            );
        }
        // Digests are judged first.
        let expected = Expected {
            tree: digest(0x12),
            ..named("other")
        };
        assert_eq!(check(&record, &expected), Err(Refusal::TreeMismatch));
    }

    #[test]
    fn a_digest_differing_in_one_bit_is_a_mismatch() {
        let near = |byte: u8, at: usize| {
            let mut bytes = [byte; 32];
            bytes[at] ^= 1;
            ContentDigest::from_bytes(bytes)
        };
        let record = sign(&vector(), &test_key(0));
        for at in [0, 31] {
            for (expected, refusal) in [
                (
                    Expected {
                        tree: near(0x11, at),
                        ..all_three()
                    },
                    Refusal::TreeMismatch,
                ),
                (
                    Expected {
                        policy: Some(near(0x22, at)),
                        ..all_three()
                    },
                    Refusal::PolicyMismatch,
                ),
                (
                    Expected {
                        report: Some(near(0x33, at)),
                        ..all_three()
                    },
                    Refusal::ReportMismatch,
                ),
            ] {
                assert_eq!(check(&record, &expected), Err(refusal), "byte {at}");
            }
        }
    }

    #[test]
    fn a_signature_problem_is_reported_before_any_content() {
        // Signed by another key, and about another tree: only the first is reported,
        // because nothing in an unverified payload is looked at.
        let other = Statement::new(digest(1), digest(2), digest(3), "x").unwrap();
        let record = sign(&other, &test_key(1));
        assert_eq!(check(&record, &all_three()), Err(Refusal::BadSignature));
        assert_eq!(
            verify(
                vector_envelope().as_bytes(),
                &test_key(2).public_key(),
                &all_three()
            ),
            Err(Refusal::BadSignature)
        );
    }

    #[test]
    fn a_signed_payload_of_another_type_is_refused() {
        // Correctly signed, with the statement bytes, but declared as something else.
        for payload_type in [
            "application/vnd.in-toto.provenance+json",
            "application/json",
            "APPLICATION/VND.IN-TOTO+JSON",
            "",
        ] {
            let record = dsse::seal(payload_type, VECTOR.as_bytes(), &test_key(0));
            assert_eq!(
                check(&record, &all_three()),
                Err(Refusal::WrongPayloadType),
                "{payload_type}"
            );
        }
    }

    #[test]
    fn a_signed_payload_that_is_not_our_statement_is_refused() {
        for (body, error) in [
            (String::new(), StatementError::Malformed),
            ("hello world".to_owned(), StatementError::Malformed),
            (
                VECTOR[..VECTOR.len() - 2].to_owned(),
                StatementError::Malformed,
            ),
            (format!("{VECTOR} "), StatementError::NonCanonical),
            (
                VECTOR.replace("provenance/v1", "provenance/v0.2"),
                StatementError::NonCanonical,
            ),
            (
                VECTOR.replace("\"predicate\":{", "\"predicate\":{\"extra\":1,"),
                StatementError::NonCanonical,
            ),
            (
                VECTOR.replace("https://example.com/ci", ""),
                StatementError::EmptyBuilderId,
            ),
        ] {
            let record = dsse::seal(PAYLOAD_TYPE, body.as_bytes(), &test_key(0));
            assert_eq!(
                check(&record, &all_three()),
                Err(Refusal::Statement(error)),
                "{body}"
            );
        }
    }

    proptest! {
        #[test]
        fn any_one_byte_change_never_verifies_as_something_else(
            index in any::<prop::sample::Index>(),
            byte in any::<u8>(),
        ) {
            let mut record = vector_envelope().into_bytes();
            let index = index.index(record.len());
            record[index] = byte;
            // Either refused, or (same byte, or the other alphabet's spelling of one
            // base64 digit) the very same statement.
            if let Ok(statement) = verify(&record, &test_key(0).public_key(), &all_three()) {
                prop_assert_eq!(statement, vector());
            }
        }

        #[test]
        fn verifies_exactly_when_the_presented_digests_match(
            signed in any::<[[u8; 32]; 3]>(),
            // Per digest: present it unchanged, or with this one bit flipped.
            flips in any::<[Option<u8>; 3]>(),
            pin_policy in any::<bool>(),
            pin_report in any::<bool>(),
        ) {
            let [tree, policy, report] = signed.map(ContentDigest::from_bytes);
            let statement = Statement::new(tree, policy, report, "ci").unwrap();
            let mut presented = signed;
            for (bytes, flip) in presented.iter_mut().zip(flips) {
                if let Some(bit) = flip {
                    bytes[usize::from(bit / 8)] ^= 1 << (bit % 8);
                }
            }
            let [want_tree, want_policy, want_report] = presented.map(ContentDigest::from_bytes);
            let expected = Expected {
                tree: want_tree,
                policy: pin_policy.then_some(want_policy),
                report: pin_report.then_some(want_report),
                builder: None,
            };
            let matches = flips[0].is_none()
                && (!pin_policy || flips[1].is_none())
                && (!pin_report || flips[2].is_none());
            let record = sign(&statement, &test_key(0));
            let result = verify(record.as_bytes(), &test_key(0).public_key(), &expected);
            prop_assert_eq!(result.is_ok(), matches);
        }
    }
}
