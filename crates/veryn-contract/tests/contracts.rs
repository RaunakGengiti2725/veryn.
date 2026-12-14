use std::collections::BTreeSet;

use veryn_contract::*;
use veryn_core::id::{ContentDigest, RepoPath, SemanticKey};

const MIN: &str = include_str!("fixtures/minimal.toml");
const FULL: &str = include_str!("fixtures/full.toml");

fn minimal() -> Contract {
    parse(MIN).unwrap().remove(0)
}

fn document(status: &str, metadata: &str) -> String {
    format!("{}\n{metadata}\n", MIN.replace("candidate", status))
}

fn reject(input: &str, path: &str) {
    let error = parse(input).unwrap_err().to_string();
    assert!(error.contains(path), "{error} did not name {path}");
}

#[test]
fn parse_accepts_minimal_and_full_examples() {
    assert_eq!(
        parse(MIN).unwrap(),
        [Contract {
            id: "title".into(),
            kind: Kind::Preserved,
            statement: "Preserve the title.".into(),
            target: Target {
                action: Some("edit".into()),
                ..Target::default()
            },
            state: State {
                status: Status::Candidate,
                review: None,
                checked: None,
                invalidated: None
            },
        }]
    );
    assert_eq!(
        parse(FULL).unwrap(),
        [
            Contract {
                id: "edit-1".into(),
                kind: Kind::Required,
                statement: "Save the title.".into(),
                target: Target {
                    action: Some("edit".into()),
                    pred: Some("TitleSaved".into()),
                    callee: Some("save".into()),
                    function: Some(
                        SemanticKey::new(RepoPath::new("src/docs.ts").unwrap(), "Doc::save", 0)
                            .unwrap()
                    ),
                },
                state: State {
                    status: Status::CheckedAtRevision,
                    review: Some(Review::Human {
                        by: "editor".into(),
                        at: "first review".into()
                    }),
                    checked: Some(ContentDigest::from_bytes([0; 32])),
                    invalidated: None,
                },
            },
            Contract {
                id: "draft".into(),
                kind: Kind::Allowed,
                statement: "Allow drafts.".into(),
                target: Target {
                    pred: Some("Draft".into()),
                    ..Target::default()
                },
                state: State {
                    status: Status::Invalidated,
                    review: Some(Review::Rule("draft-rule".into())),
                    checked: None,
                    invalidated: Some("Scope changed.".into())
                },
            },
            Contract {
                id: "locale".into(),
                kind: Kind::Assumption,
                statement: "Assume one locale.".into(),
                target: Target {
                    callee: Some("format".into()),
                    ..Target::default()
                },
                state: State {
                    status: Status::Retired,
                    review: None,
                    checked: None,
                    invalidated: None
                },
            }
        ]
    );
}

#[test]
fn parse_rejects_unknown_keys_with_path() {
    reject(&MIN.replace("schema", "scheema"), "scheema");
    reject(&MIN.replace("target", "targt"), "contract[0].targt");
    reject(&format!("extra = 1\n{MIN}"), "extra");
    reject(&document("candidate", "extra = 1"), "contract[0].extra");
    for (field, index, table) in [
        ("action =", 0, "target"),
        ("by =", 0, "review"),
        ("revision =", 0, "checked"),
        ("reason =", 1, "invalidated"),
    ] {
        reject(
            &FULL.replace(field, &format!("extra = 1\n{field}")),
            &format!("contract[{index}].{table}.extra"),
        );
    }
    let error = parse("schema = ]").unwrap_err().to_string();
    assert!(
        error.contains("line 1") && error.contains("column"),
        "{error}"
    );
}

#[test]
fn parse_rejects_duplicate_ids_bad_ids_and_bad_schema() {
    reject(&FULL.replace("\"draft\"", "\"edit-1\""), "contract[1].id");
    for id in ["", "-a", "A", "a_b", "a b", &"a".repeat(65)] {
        reject(
            &MIN.replace("\"title\"", &format!("\"{id}\"")),
            "contract[0].id",
        );
    }
    assert!(parse(&MIN.replace("\"title\"", &format!("\"0{}\"", "a".repeat(63)))).is_ok());
    reject(&MIN.replace("/0", "/1"), "schema");
    reject(&MIN.replace("Preserve the title.", "  "), "statement");
    reject(&MIN.replace("action = \"edit\"", ""), "target");
    reject(
        &MIN.replace("action = \"edit\"", "function = \"doc::save#01\""),
        "target.function",
    );
    reject(&FULL.replace("b3:", "sha:"), "checked.revision");
    for bad in ["preserved", "candidate", "schema =", "target ="] {
        assert!(parse(&MIN.replace(bad, "other")).is_err());
    }
}

#[test]
fn parse_rejects_status_without_required_metadata() {
    for (status, field) in [
        ("reviewed", "review"),
        ("enforced", "review"),
        ("checked", "review"),
        ("invalidated", "invalidated"),
    ] {
        reject(&document(status, ""), field);
    }
    reject(&document("checked", "review = {rule='r'}"), "checked");
    reject(&document("reviewed", "review = {rule='r'}"), "review");
    reject(
        &document("invalidated", "invalidated = {reason=' '}"),
        "invalidated.reason",
    );
    for review in [
        "",
        "by='a'",
        "at='now'",
        "by=' ',at='now'",
        "by='a',at=''",
        "rule=''",
        "rule='Bad'",
        "rule='r',by='a',at='now'",
    ] {
        reject(
            &document("candidate", &format!("review = {{{review}}}")),
            "contract[0].review",
        );
    }
}

#[test]
fn semantic_key_text_round_trips_and_rejects_noncanonical() {
    for text in ["a.ts::Doc::save#0", "b.ts::<anon>#4294967295", "x::a#b#4"] {
        assert_eq!(
            format_semantic_key(&parse_semantic_key(text).unwrap()).unwrap(),
            text
        );
    }
    for text in [
        "x::a#01",
        "x::a#+1",
        "x::a#",
        "x::a",
        "x::a#4294967296",
        "a/../b::a#1",
        "x::#0",
        "x#1",
    ] {
        assert!(parse_semantic_key(text).is_err(), "{text}");
    }
    for path in ["a::b", "a:"] {
        let key = SemanticKey::new(RepoPath::new(path).unwrap(), "f", 1).unwrap();
        assert!(format_semantic_key(&key).is_err());
    }
}

#[test]
fn parse_rejects_metadata_the_status_cannot_carry() {
    let review = "review = {by='editor',at='now'}";
    let checked = format!("checked = {{revision='b3:{}'}}", "0".repeat(64));
    let invalidated = "invalidated = {reason='changed'}";
    for status in ["candidate", "reviewed", "enforced"] {
        let prefix = if status == "candidate" { "" } else { review };
        reject(
            &document(status, &format!("{prefix}\n{checked}")),
            "contract[0].checked",
        );
        reject(
            &document(status, &format!("{prefix}\n{invalidated}")),
            "contract[0].invalidated",
        );
    }
    let history = format!("{review}\n{checked}\n{invalidated}");
    reject(&document("checked", &history), "contract[0].invalidated");
    for status in ["invalidated", "retired"] {
        let state = &parse(&document(status, &history)).unwrap()[0].state;
        assert!(matches!(state.review, Some(Review::Human { .. })));
        assert_eq!(state.checked, Some(ContentDigest::from_bytes([0; 32])));
        assert_eq!(state.invalidated.as_deref(), Some("changed"));
    }
}

#[test]
fn status_check_rejects_unapproved_rule_enforcement() {
    for status in ["enforced", "checked"] {
        let checked = if status == "checked" {
            format!("\nchecked = {{revision='b3:{}'}}", "0".repeat(64))
        } else {
            String::new()
        };
        for review in ["rule='draft-rule'", "by='editor',at='now'"] {
            let text = document(status, &format!("review = {{{review}}}{checked}"));
            let c = &parse(&text).unwrap()[0];
            for rules in [
                BTreeSet::new(),
                BTreeSet::from(["other".into()]),
                BTreeSet::from(["draft-rule".into()]),
            ] {
                assert_eq!(
                    check_status(c, &rules).is_ok(),
                    review.starts_with("by") || rules.contains("draft-rule")
                );
            }
        }
    }
}

#[test]
fn digest_ignores_lifecycle_fields() {
    let original = minimal();
    let mut changed = original.clone();
    changed.state = parse(FULL).unwrap()[0].state.clone();
    changed.state.invalidated = Some("expired".into());
    assert!(!invalidates(&original, &changed));
    assert_eq!(file_digest(&[original]), file_digest(&[changed]));
    let other = parse("schema='veryn.contracts/0'\n[[contract]]\nstatement='Preserve the title.'\nstatus='candidate'\nkind='preserved'\nid='title'\n[contract.target]\naction='edit'").unwrap();
    assert_eq!(contract_digest(&other[0]), contract_digest(&minimal()));
    assert_eq!(
        contract_digest(&minimal()).to_string(),
        "b3:61bf6ddf16d426369e58c37311a01e85f4e4b4b8e25148025e5ab235770e17e3"
    );
}

#[test]
fn digest_changes_with_semantics() {
    let c = minimal();
    for (old, new) in [
        ("Preserve", "Keep"),
        ("edit", "rename"),
        ("preserved", "allowed"),
        ("\"title\"", "\"headline\""),
    ] {
        let changed = parse(&MIN.replace(old, new)).unwrap();
        assert!(invalidates(&c, &changed[0]));
        assert_ne!(file_digest(std::slice::from_ref(&c)), file_digest(&changed));
    }
    assert!(invalidates(
        &parse(FULL).unwrap()[0],
        &parse(&FULL.replace("#0", "#1")).unwrap()[0]
    ));
}

#[test]
fn digest_is_order_independent_for_the_file() {
    let mut contracts = parse(FULL).unwrap();
    let before = file_digest(&contracts);
    contracts.reverse();
    assert_eq!(before, file_digest(&contracts));
    assert_ne!(before, file_digest(&contracts[1..]));
    let mut same_id = [minimal(), minimal()];
    same_id[1].statement = "Keep the subtitle.".into();
    let before = file_digest(&same_id);
    same_id.reverse();
    assert_eq!(before, file_digest(&same_id));
    assert_ne!(before, file_digest(&same_id[..1]));
}
