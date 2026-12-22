//! Independent source-level expectations run before any reference comparison.
#[path = "fixtures_ts/boundaries.rs"]
mod boundaries;
#[path = "fixtures_ts/cases.rs"]
mod cases;
#[path = "fixtures_ts/control_flow.rs"]
mod control_flow;
#[path = "support/unparsed.rs"]
mod unparsed;
#[path = "fixtures_ts/wire.rs"]
mod wire;
use std::{collections::BTreeMap, fs, io::Write, path::Path, process::Command, sync::OnceLock};
use veryn_core::{
    canon::{to_compact_document, to_pretty_document},
    id::{ContentDigest, EvidenceId, RepoPath},
    snapshot::Language,
};
use veryn_store::capture::{self, CaptureOptions};
use veryn_verify::{cold, policy};
use wire::*;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/ts");
const CP: &str = "cp01_workspace_family";

fn names(dir: &Path) -> Vec<String> {
    let mut names = fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let e = entry.unwrap();
            assert!(!e.file_type().unwrap().is_symlink());
            e.file_name().into_string().unwrap()
        })
        .collect::<Vec<_>>();
    names.sort();
    names
}

fn inputs(manifest: &'static str, files: fn(&str) -> Vec<String>) -> Vec<&'static str> {
    let roots = Path::new(FIXTURES);
    let mut all = vec![];
    for line in manifest.lines() {
        let (name, digest) = line.split_once(' ').unwrap();
        all.push(name);
        let dir = roots.join(name);
        let sources = files(name);
        assert_eq!(
            names(&dir.join("src")),
            sources.iter().map(|s| &s[4..]).collect::<Vec<_>>()
        );
        let mut entries = names(&dir);
        if name == CP {
            assert_eq!(
                entries,
                [
                    "FIXTURE.md",
                    "expected.json",
                    "expected.summary",
                    "policy.toml",
                    "src"
                ]
            );
        } else {
            entries.retain(|s| s != "expected.json");
            assert_eq!(entries, ["FIXTURE.md", "policy.toml", "src"]);
        }
        // Length framing separates adjacent files even if one is empty.
        let mut bytes = vec![];
        for path in sources
            .iter()
            .map(String::as_str)
            .chain(["policy.toml", "FIXTURE.md"])
        {
            let data = fs::read(dir.join(path)).unwrap();
            bytes.extend((data.len() as u64).to_le_bytes());
            bytes.extend(data);
        }
        assert_eq!(
            ContentDigest::of_bytes(&bytes).to_string(),
            digest,
            "{name}"
        );
    }
    assert!(all.windows(2).all(|pair| pair[0] < pair[1]));
    all
}

fn inventory() -> Vec<&'static str> {
    let all = inputs(include_str!("fixtures_ts/inputs.txt"), cases::files);
    assert_eq!(all.len(), 35);
    let controls = inputs(include_str!("fixtures_ts/control_inputs.txt"), |_| {
        control_flow::files()
    });
    assert_eq!(controls, control_flow::NAMES);
    let mut union = all.clone();
    union.extend(controls);
    union.sort_unstable();
    assert_eq!(names(Path::new(FIXTURES)), union);
    all.into_iter().filter(|name| *name != CP).collect()
}

fn cli(root: &Path, pretty: bool) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_veryn"));
    cmd.arg("analyze").arg(root).args(["--format", "json"]);
    if pretty {
        cmd.arg("--pretty");
    }
    let out = cmd.output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{root:?} {out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.starts_with('{') && text.ends_with("}\n") && !text.contains('\r'));
    assert!(!text.contains(root.to_str().unwrap()));
    assert!(!text.contains(root.canonicalize().unwrap().to_str().unwrap()));
    text
}
fn compact(pretty: &str) -> String {
    let mut out = String::new();
    let (mut quoted, mut escaped) = (false, false);
    for ch in pretty.chars() {
        if !quoted && matches!(ch, ' ' | '\t' | '\n' | '\r') {
            continue;
        }
        out.push(ch);
        if escaped {
            escaped = false;
        } else if quoted && ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            quoted = !quoted;
        }
    }
    assert!(!quoted && !escaped);
    out.push('\n');
    out
}

struct Output {
    doc: Document,
    pretty: String,
    compact: String,
}
fn read(root: &Path) -> Output {
    let options =
        CaptureOptions::with_analyzed(cold::EXTENSIONS.map(|ext| (ext, Language::TypeScript)));
    let snapshot =
        capture::from_dir(root, &RepoPath::new("policy.toml").unwrap(), &options).unwrap();
    let policy = policy::parse(snapshot.policy().text()).unwrap();
    let report = cold::analyze(&snapshot).unwrap();
    let pretty = cli(root, true);
    let raw = cli(root, false);
    assert_eq!(raw, compact(&pretty));
    let [pretty, raw] = [pretty, raw].map(|out| unparsed::deep_report(root, &out));
    assert_eq!(raw, to_compact_document(&report));
    assert_eq!(pretty, to_pretty_document(&report));
    let doc: Document = serde_json::from_str(&raw).unwrap();
    assert_eq!(doc, serde_json::from_str(&pretty).unwrap());
    assert_eq!(doc.schema, "veryn.analysis/0");
    assert_eq!(
        doc.analyzer,
        Analyzer {
            name: "veryn-cold".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            ir_version: 2,
            deps: Deps {
                oxc: "0.162.0".into()
            }
        }
    );
    assert_eq!(
        doc.inputs,
        Inputs {
            snapshot: snapshot.digest().to_string(),
            parser_ir_version: 2,
            resolver_config_hash: "none".into(),
            package_resolution_hash: "none".into(),
            framework_pack_versions: vec![],
            policy_version: policy.version().to_string(),
            rule_versions: vec!["perm-dataflow/0".into()],
            bounds: Bounds {
                max_transfers_per_fn: 100000,
                max_dm_states: 64,
                max_scc_iters: 64,
                depth_cap: 64,
                vn_max_rounds: 64,
                prescan_max_bytes: 2097152,
                prescan_max_depth: 1024,
                prescan_max_tokens: 2049
            }
        }
    );
    assert_eq!(doc.obligations.len(), report.obligations.len());
    for (finding, actual) in doc.obligations.iter().zip(&report.obligations) {
        let [e] = finding.evidence.as_slice() else {
            panic!("one evidence item required")
        };
        assert_eq!(e.inputs_digest, report.inputs.digest().to_string());
        let mut ledger = actual.task.ledger.evidence_log();
        let item = ledger.next().unwrap();
        assert!(ledger.next().is_none());
        assert_eq!(item.id(), EvidenceId::derive(item.body()));
        assert_eq!(e.id, item.id().to_string());
        assert_eq!(e.obligation, finding.id);
        assert_eq!(
            actual.task.state,
            actual.task.ledger.aggregate(&report.inputs.digest()).state
        );
    }
    Output {
        doc,
        pretty,
        compact: raw,
    }
}

// Digest fields were checked against the captured report above. All other
// fields, including obligation identities, must match the handwritten model.
fn claims(doc: &Document) -> Vec<Finding> {
    let mut findings = doc.obligations.clone();
    for f in &mut findings {
        for e in &mut f.evidence {
            e.id.clear();
            e.inputs_digest.clear();
        }
    }
    findings
}
fn checked() -> &'static BTreeMap<&'static str, Output> {
    static ALL: OnceLock<BTreeMap<&str, Output>> = OnceLock::new();
    ALL.get_or_init(|| {
        inventory()
            .into_iter()
            .map(|name| {
                let out = read(&Path::new(FIXTURES).join(name));
                cases::coverage(name, &out.doc);
                assert_eq!(claims(&out.doc), cases::expected(name), "{name}");
                (name, out)
            })
            .collect()
    })
}

#[test]
fn structural_inventory_and_all_verdicts() {
    let all = checked();
    assert_eq!(all.len(), 34);
    let mut counts = [0; 3];
    for f in all.values().flat_map(|o| &o.doc.obligations) {
        counts[match f.evidence[0].class.as_str() {
            "EstablishedUnderModel" => 0,
            "StaticCandidate" => 1,
            "Unknown" => 2,
            _ => panic!("unexpected evidence"),
        }] += 1;
    }
    assert_eq!(counts, [3, 7, 20]);
}

#[test]
fn structural_twins() {
    let all = checked();
    for (left, right) in [
        ("f03_alt_branch_join", "f03_twin"),
        ("f03_alt_branch_join_edit", "f03_twin"),
        ("f06_rebind_cold_v1", "f06_rebind_cold_v2"),
    ] {
        let a = &all[left].doc;
        let b = &all[right].doc;
        assert_eq!(a.inputs.policy_version, b.inputs.policy_version);
        assert_ne!(a.inputs.snapshot, b.inputs.snapshot);
        let proof = &a.obligations[0];
        let miss = &b.obligations[0];
        assert_eq!(proof.id, miss.id);
        assert_eq!(proof.requirement, miss.requirement);
        assert_eq!(proof.state, State::Resolved("EstablishedUnderModel".into()));
        assert_eq!(miss.state, State::Resolved("StaticCandidate".into()));
        assert!(miss.evidence[0].path_witness.is_some());
    }
    let a = "f02_variant_loader_receives_principal";
    let b = "f02_variant_non_guard";
    let source =
        |id: &str| fs::read(Path::new(FIXTURES).join(id).join("src/workspace.ts")).unwrap();
    assert_eq!(source(a), source(b));
    assert_ne!(
        all[a].doc.inputs.policy_version,
        all[b].doc.inputs.policy_version
    );
    assert_eq!(all[a].doc.obligations[0].id, all[b].doc.obligations[0].id);
    assert_ne!(
        all[a].doc.obligations[0].state,
        all[b].doc.obligations[0].state
    );
}

#[test]
fn structural_rejects_omissions_and_false_claims() {
    let all = checked();
    let name = "u_dynamic_call";
    let raw = &all[name].compact;
    for field in [
        r#""path_witness":null,"#,
        r#""ordinal":0,"#,
        r#""witness_extent":null,"#,
    ] {
        let missing = raw.replacen(field, "", 1);
        assert_ne!(&missing, raw);
        assert!(serde_json::from_str::<Document>(&missing).is_err());
    }
    let file = &all["u_parse_error_fatal"].compact;
    assert!(serde_json::from_str::<Document>(&file.replace(r#""function":null,"#, "")).is_err());
    let mut doc = all[name].doc.clone();
    let expected = cases::expected(name);
    assert_eq!(claims(&doc), expected);
    doc.obligations.push(doc.obligations[0].clone());
    assert_ne!(claims(&doc), expected);
    let wrong: Document = serde_json::from_str(&raw.replace("DynamicCall", "OpaqueCall")).unwrap();
    assert_ne!(claims(&wrong), expected);
    let mut empty = all["coverage_unlisted"].doc.clone();
    empty.obligations.push(doc.obligations[0].clone());
    assert_ne!(claims(&empty), cases::expected("coverage_unlisted"));
}

#[test]
fn structural_records_require_objects_and_closed_fields() {
    let out = &checked()["u_dynamic_call"];
    assert_eq!(
        serde_json::from_str::<Document>(&out.compact).unwrap(),
        out.doc
    );
    for (field, replacement) in [
        (r#""assumption_checks":{}"#, r#""assumption_checks":[]"#),
        (r#""deps":{"oxc":"0.162.0"}"#, r#""deps":["0.162.0"]"#),
        (
            r#""assumption_checks":{}"#,
            r#""assumption_checks":{"extra":1}"#,
        ),
        (r#""ordinal":0"#, r#""ordinal":0,"ordinal":0"#),
    ] {
        let changed = out.compact.replacen(field, replacement, 1);
        assert_ne!(changed, out.compact);
        assert!(
            serde_json::from_str::<Document>(&changed).is_err(),
            "{replacement}"
        );
    }
}

#[test]
fn canonical_references() {
    let all = checked();
    let path = |name: &str| Path::new(FIXTURES).join(name).join("expected.json");
    if std::env::var_os("VERYN_BLESS").as_deref() == Some(std::ffi::OsStr::new("1")) {
        assert!(all.keys().all(|name| !path(name).try_exists().unwrap()));
        for (name, out) in all {
            fs::File::create_new(path(name))
                .unwrap()
                .write_all(out.pretty.as_bytes())
                .unwrap();
        }
    }
    for (name, out) in all {
        let reference = fs::read_to_string(path(name)).unwrap();
        assert_eq!(out.pretty, reference, "{name}");
        assert_eq!(out.compact, compact(&reference), "{name}");
    }
}
