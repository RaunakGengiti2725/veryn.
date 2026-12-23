//! Control-flow evidence is checked independently of the reference bytes.
use super::*;

pub(super) const NAMES: [&str; 6] = [
    "label_exit",
    "label_exit_twin",
    "loop_guard",
    "loop_guard_twin",
    "switch_fallthrough",
    "switch_fallthrough_twin",
];
/// Right handlers that are Unknown.
const WITHHELD: [&str; 2] = ["loop_guard", "switch_fallthrough"];
const FILE: &str = "src/workspace.ts";
const GUARD: &str = "requireWorkspaceAdmin";
const SINK: &str = "saveWorkspace";

pub(super) fn files() -> Vec<String> {
    ["src/auth.ts", "src/db.ts", FILE].map(String::from).into()
}

fn at(pos: &str) -> String {
    format!("{FILE}:{pos}")
}

// read() already checked the header against the snapshot and policy, and
// recomputed the ledger result, evidence ID and input digest. Keep those
// validated identities in the comparison, including for negative controls.
fn expected(name: &str, verified: &Output) -> Document {
    let twin = name.ends_with("_twin");
    let base = name.strip_suffix("_twin").unwrap_or(name);
    let (resource, guards, proof, branch, miss): (_, &[&str], _, _, _) = match base {
        "label_exit" => ("ws#0", &["8:13", "11:11"], "13:9", "7:9", "12:9"),
        "loop_guard" => ("other#0", &["7:9"], "10:11", "8:10", "10:11"),
        "switch_fallthrough" => ("ws#0", &["8:13", "10:16"], "11:13", "7:10", "10:13"),
        _ => panic!("unexpected fixture {name}"),
    };
    let switch = base == "switch_fallthrough";
    let root = key(FILE, "updateWorkspace");
    let stable = Stable {
        pred: "Allowed".into(),
        action: "update".into(),
        principal_role: "param:0".into(),
        resource_binding: "arg-role:arg:0".into(),
    };
    let id = cases::obligation_id(&root, SINK, &stable);
    // A switch or a loop between an awaited check and the write costs the proof of a
    // right handler.
    let withheld = !twin && WITHHELD.contains(&base);
    let class = if twin {
        "StaticCandidate"
    } else if withheld {
        "Unknown"
    } else {
        "EstablishedUnderModel"
    };
    let guard = |ordinal| Site {
        ordinal,
        ..site(&root, "guard", GUARD)
    };
    let causes: Vec<String> = if withheld {
        vec!["MayMutation".into()]
    } else {
        vec![]
    };
    let digest = &verified.doc.obligations[0].evidence[0];
    let evidence = Evidence {
        id: digest.id.clone(),
        inputs_digest: digest.inputs_digest.clone(),
        obligation: id.clone(),
        class: class.into(),
        checker: "perm-dataflow/0".into(),
        assumptions: if twin || withheld {
            vec![]
        } else {
            [
                "A1-guard-semantics-per-policy",
                "A2-property-reads-pure",
                "A3-policy-complete-for-entry",
                "A4-no-guard-monkeypatching",
                "A7-given-functions-leave-checked-values",
                "A8-entry-objects-not-shared",
            ]
            .map(String::from)
            .into()
        },
        assumption_checks: Empty {},
        bounds: (),
        witness_extent: (),
        witness_trace: (),
        coverage: if twin || withheld { "None" } else { "Complete" }.into(),
        fact_origins: if twin || withheld {
            vec![]
        } else {
            guards
                .iter()
                .enumerate()
                .map(|(i, pos)| Origin {
                    at: at(pos),
                    site: guard(i as u32),
                    fact: format!("WorkspaceAdmin(user#0,{resource})"),
                })
                .collect()
        },
        path_witness: twin.then(|| Witness {
            steps: vec![
                Step {
                    at: at(branch),
                    note: "branch true".into(),
                },
                Step {
                    at: at(miss),
                    note: format!("no derivation for {resource}"),
                },
            ],
        }),
        near_misses: if name == "loop_guard_twin" {
            vec![Miss {
                at: at("7:9"),
                guard: guard(0),
                covers: "ws#0".into(),
            }]
        } else {
            vec![]
        },
        unknown_causes: causes.clone(),
    };
    let finding = Finding {
        id,
        stable_requirement: stable,
        requirement: Need {
            pred: "Allowed".into(),
            principal: (!withheld).then(|| "user#0".into()),
            action: "update".into(),
            resource: (!withheld).then(|| resource.into()),
            candidates: if withheld {
                vec![]
            } else {
                vec![resource.into()]
            },
        },
        slice_root: root.clone(),
        site: Sink {
            kind: "sink".into(),
            callee_hint: SINK.into(),
            ordinal: 0,
            at: at(if twin { miss } else { proof }),
        },
        state: if withheld {
            State::Unknown(causes)
        } else {
            State::Resolved(class.into())
        },
        evidence: vec![evidence],
        taints: vec![],
    };
    // Equality at each switch case is unsupported. Both branch edges are
    // modeled and neither diagnostic is an unknown cause at the sink.
    let unknowns = if switch {
        ["7:10", if twin { "9:10" } else { "10:10" }]
            .map(|pos| Diagnostic {
                path: FILE.into(),
                function: Some(root.clone()),
                at: Some(at(pos)),
                cause: "UnsupportedConstruct".into(),
            })
            .into()
    } else {
        vec![]
    };
    Document {
        schema: verified.doc.schema.clone(),
        analyzer: verified.doc.analyzer.clone(),
        inputs: verified.doc.inputs.clone(),
        obligations: vec![finding],
        unknowns,
        coverage: Inventory {
            files: files(),
            skipped_files: vec![],
            excluded_dirs: vec![],
            unmodeled_sinks: vec![],
            unknown_functions: vec![],
        },
        functions: vec![
            Function {
                key: key("src/auth.ts", GUARD),
                coverage: "Complete".into(),
            },
            Function {
                key: key("src/db.ts", "loadWorkspace"),
                coverage: "Complete".into(),
            },
            Function {
                key: key("src/db.ts", SINK),
                coverage: "Complete".into(),
            },
            Function {
                key: root,
                coverage: if switch { "Partial" } else { "Complete" }.into(),
            },
        ],
    }
}

fn controls() -> &'static BTreeMap<&'static str, Output> {
    static ALL: OnceLock<BTreeMap<&str, Output>> = OnceLock::new();
    ALL.get_or_init(|| {
        inventory();
        NAMES
            .into_iter()
            .map(|name| {
                let out = read(&Path::new(FIXTURES).join(name));
                assert_eq!(out.doc, expected(name, &out), "{name}");
                (name, out)
            })
            .collect()
    })
}

#[test]
fn structural_inventory_and_verdicts() {
    assert_eq!(controls().len(), 6);
}

#[test]
fn structural_twins() {
    for [proof, twin] in NAMES.as_chunks::<2>().0 {
        let policy =
            |name: &str| fs::read(Path::new(FIXTURES).join(name).join("policy.toml")).unwrap();
        assert_eq!(policy(proof), policy(twin));
        let a = &controls()[proof].doc;
        let b = &controls()[twin].doc;
        assert_eq!(a.inputs.policy_version, b.inputs.policy_version);
        assert_ne!(a.inputs.snapshot, b.inputs.snapshot);
        let (a, b) = (&a.obligations[0], &b.obligations[0]);
        assert!(!a.id.is_empty());
        assert_eq!(a.id, b.id);
        assert_eq!(a.stable_requirement, b.stable_requirement);
        if WITHHELD.contains(proof) {
            assert_eq!(a.state, State::Unknown(vec!["MayMutation".into()]));
        } else {
            assert_eq!(a.requirement, b.requirement);
            assert_eq!(a.state, State::Resolved("EstablishedUnderModel".into()));
        }
        assert_eq!(b.state, State::Resolved("StaticCandidate".into()));
    }
}

#[test]
fn structural_rejects_mutations() {
    for (&name, out) in controls() {
        let want = expected(name, out);
        let reject = |mutate: fn(&mut Document)| {
            let mut doc = out.doc.clone();
            mutate(&mut doc);
            assert_ne!(doc, want, "{name}");
        };
        reject(|d| d.inputs.snapshot.clear());
        reject(|d| d.inputs.policy_version.clear());
        reject(|d| d.functions[2].coverage.clear());
        reject(|d| d.functions[3].coverage.clear());
        reject(|d| {
            d.coverage.files.pop();
        });
        reject(|d| d.obligations.clear());
        reject(|d| d.obligations[0].id.clear());
        reject(|d| d.obligations[0].slice_root.disambiguator += 1);
        reject(|d| d.obligations[0].site.ordinal += 1);
        reject(|d| d.obligations[0].site.at = at("1:1"));
        // The withheld row has neither, so there a value is the change.
        reject(|d| {
            let resource = &mut d.obligations[0].requirement.resource;
            *resource = resource.is_none().then(|| "ws#0".into());
        });
        reject(|d| {
            let principal = &mut d.obligations[0].requirement.principal;
            *principal = principal.is_none().then(|| "user#0".into());
        });
        reject(|d| d.obligations[0].requirement.action.clear());
        reject(|d| d.obligations[0].stable_requirement.pred.clear());
        reject(|d| d.obligations[0].evidence[0].id.clear());
        reject(|d| d.obligations[0].evidence[0].inputs_digest.clear());
        reject(|d| d.obligations[0].evidence[0].obligation.clear());
        reject(|d| {
            d.obligations[0].evidence[0]
                .unknown_causes
                .push("UnsupportedConstruct".into())
        });
        reject(|d| {
            d.obligations[0].evidence[0]
                .assumptions
                .push("extra".into())
        });
        if !want.unknowns.is_empty() {
            reject(|d| {
                d.unknowns.remove(0);
            });
            reject(|d| {
                d.unknowns.pop();
            });
        }
        if name.ends_with("_twin") {
            reject(|d| d.obligations[0].state = State::Resolved("EstablishedUnderModel".into()));
            reject(|d| d.obligations[0].evidence[0].path_witness = None);
            reject(|d| {
                d.obligations[0].evidence[0]
                    .path_witness
                    .as_mut()
                    .unwrap()
                    .steps
                    .reverse()
            });
            reject(|d| {
                d.obligations[0].evidence[0]
                    .path_witness
                    .as_mut()
                    .unwrap()
                    .steps[1]
                    .note
                    .clear()
            });
            reject(|d| {
                d.obligations[0].evidence[0]
                    .path_witness
                    .as_mut()
                    .unwrap()
                    .steps[0]
                    .at = at("1:1")
            });
        } else if WITHHELD.contains(&name) {
            reject(|d| d.obligations[0].state = State::Resolved("EstablishedUnderModel".into()));
            reject(|d| d.obligations[0].state = State::Resolved("StaticCandidate".into()));
            reject(|d| d.obligations[0].state = State::Unknown(vec![]));
            reject(|d| d.obligations[0].evidence[0].unknown_causes.clear());
        } else {
            reject(|d| d.obligations[0].state = State::Resolved("StaticCandidate".into()));
            reject(|d| d.obligations[0].evidence[0].assumptions.clear());
            reject(|d| d.obligations[0].evidence[0].fact_origins.clear());
            reject(|d| {
                let origins = &mut d.obligations[0].evidence[0].fact_origins;
                origins.push(origins[0].clone());
            });
            reject(|d| d.obligations[0].evidence[0].fact_origins[0].fact.clear());
        }
        if name == "loop_guard_twin" {
            reject(|d| d.obligations[0].evidence[0].near_misses[0].covers.clear());
        }
    }
}

#[test]
fn canonical_references() {
    for (name, out) in controls() {
        let reference =
            fs::read_to_string(Path::new(FIXTURES).join(name).join("expected.json")).unwrap();
        assert_eq!(out.pretty, reference, "{name}");
        assert_eq!(out.compact, compact(&reference), "{name}");
    }
}
