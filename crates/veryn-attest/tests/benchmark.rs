//! Runs every paired case under `benchmarks/veryn-attest` (see its README).

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use veryn_attest::{Expected, PublicKey, SigningKey, Statement, sign, verify};
use veryn_core::id::ContentDigest;

fn presented(dir: &Path) -> Expected<'static> {
    let text = fs::read_to_string(dir.join("presented.txt")).unwrap();
    let digests: BTreeMap<&str, ContentDigest> = text
        .lines()
        .map(|line| {
            let (role, digest) = line.split_once(' ').unwrap();
            (role, digest.parse().unwrap())
        })
        .collect();
    assert_eq!(digests.len(), 3);
    Expected {
        tree: digests["tree"],
        policy: Some(digests["policy"]),
        report: Some(digests["report"]),
        builder: None,
    }
}

#[test]
fn every_benchmark_case_has_its_expected_outcome() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../benchmarks/veryn-attest");
    let key = PublicKey::from_file(&dir.join("public.key")).unwrap();
    let expected = presented(&dir);

    let mut outcomes = BTreeMap::new();
    let mut expectations = BTreeMap::new();
    for entry in fs::read_dir(dir.join("cases")).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
        match path.extension().and_then(|extension| extension.to_str()) {
            Some("json") => {
                let outcome = match verify(&fs::read(&path).unwrap(), &key, &expected) {
                    Ok(_) => "Valid".to_owned(),
                    Err(refusal) => format!("{refusal:?}"),
                };
                outcomes.insert(name, outcome);
            }
            Some("expect") => {
                let text = fs::read_to_string(&path).unwrap();
                expectations.insert(name, text.trim_end().to_owned());
            }
            _ => panic!("unexpected file {}", path.display()),
        }
    }
    assert_eq!(outcomes, expectations);

    // The pair: one record that verifies, and the refusals the README lists.
    let count = |outcome: &str| outcomes.values().filter(|o| *o == outcome).count();
    assert_eq!(count("Valid"), 1);
    assert_eq!(outcomes["valid"], "Valid");
    assert_eq!(outcomes.len(), 11);
    for refusal in [
        "BadSignature",
        "TreeMismatch",
        "PolicyMismatch",
        "ReportMismatch",
        "WrongPayloadType",
        "MalformedEnvelope",
        "Statement(NonCanonical)",
    ] {
        assert!(count(refusal) >= 1, "no case is refused as {refusal}");
    }
}

#[test]
fn the_valid_case_is_what_sign_writes_today() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../benchmarks/veryn-attest");
    let expected = presented(&dir);
    let statement = Statement::new(
        expected.tree,
        expected.policy.unwrap(),
        expected.report.unwrap(),
        "https://example.com/ci",
    )
    .unwrap();
    // RFC 8032 section 7.1 TEST 1: a published key.
    let key =
        SigningKey::from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60")
            .unwrap();
    assert_eq!(
        format!("{}\n", sign(&statement, &key)),
        fs::read_to_string(dir.join("cases/valid.json")).unwrap()
    );
}
