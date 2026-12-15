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
pub struct Expected {
    /// Digest of the tree the caller is asking about.
    pub tree: ContentDigest,
    /// Digest of the policy the check must have run under, if the caller pins one.
    pub policy: Option<ContentDigest>,
    /// Digest of the report the check must have produced, if the caller pins one.
    pub report: Option<ContentDigest>,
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
/// 4. the statement's tree digest equals `expected.tree`, and its policy and report
///    digests equal `expected.policy` and `expected.report` where those are given.
///
/// Returns the verified statement. On any refusal nothing from the record is returned,
/// so unverified content cannot be mistaken for verified.
pub fn verify(record: &[u8], key: &PublicKey, expected: &Expected) -> Result<Statement, Refusal> {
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

    fn tree_only() -> Expected {
        Expected {
            tree: digest(0x11),
            policy: None,
            report: None,
        }
    }

    fn all_three() -> Expected {
        Expected {
            tree: digest(0x11),
            policy: Some(digest(0x22)),
            report: Some(digest(0x33)),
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
                },
                Refusal::TreeMismatch,
            ),
            (
                Expected {
                    tree: digest(0x11),
                    policy: Some(digest(0x33)),
                    report: Some(digest(0x22)),
                },
                Refusal::PolicyMismatch,
            ),
        ] {
            assert_eq!(check(&record, &expected), Err(refusal));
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

    #[test]
    fn envelope_refusals_pass_through() {
        assert_eq!(check("", &all_three()), Err(Refusal::MalformedEnvelope));
        let record = vector_envelope();
        assert_eq!(
            check(&record[..record.len() - 3], &all_three()),
            Err(Refusal::MalformedEnvelope)
        );
        assert_eq!(
            check(
                &record.replace("\"payload\":\"", "\"payload\":\"!"),
                &all_three()
            ),
            Err(Refusal::BadBase64)
        );
        let huge = " ".repeat(dsse::MAX_ENVELOPE_BYTES + 1);
        assert_eq!(check(&huge, &all_three()), Err(Refusal::TooLarge));
    }

    #[test]
    fn refusals_say_what_was_refused() {
        assert_eq!(
            Refusal::TreeMismatch.to_string(),
            "record is for a different tree"
        );
        assert_eq!(
            Refusal::WrongPayloadType.to_string(),
            "payload type is not application/vnd.in-toto+json"
        );
        assert_eq!(
            Refusal::Statement(StatementError::NonCanonical).to_string(),
            "statement is not in canonical form"
        );
    }

    proptest! {
        #[test]
        fn arbitrary_bytes_never_verify(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
            prop_assert!(verify(&bytes, &test_key(0).public_key(), &tree_only()).is_err());
        }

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
            signed in any::<[u8; 3]>(),
            presented in any::<[u8; 3]>(),
            pin_policy in any::<bool>(),
            pin_report in any::<bool>(),
        ) {
            let [tree, policy, report] = signed.map(|byte| digest(byte % 2));
            let statement = Statement::new(tree, policy, report, "ci").unwrap();
            let [want_tree, want_policy, want_report] = presented.map(|byte| digest(byte % 2));
            let expected = Expected {
                tree: want_tree,
                policy: pin_policy.then_some(want_policy),
                report: pin_report.then_some(want_report),
            };
            let matches = tree == want_tree
                && (!pin_policy || policy == want_policy)
                && (!pin_report || report == want_report);
            let result = verify(sign(&statement, &test_key(0)).as_bytes(), &test_key(0).public_key(), &expected);
            prop_assert_eq!(result.is_ok(), matches);
        }
    }
}
