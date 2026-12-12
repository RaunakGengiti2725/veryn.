//! Capture, prescan, parsing and lowering have distinct failure scopes.
use super::{cases, read, wire::*};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const POLICY: &str = r#"schema_version=0
[[entrypoint]]
match={file="z.ts",export="healthy"}
principal="param:0"
[[sink]]
callee={import="p",name="save"}
action="update"
resource="arg:0"
"#;
const HEALTHY: &str = "import {save} from \"p\";\nexport function healthy(u,x){save(x);}\n";
const LIMIT: usize = 2 * 1024 * 1024;

fn fresh() -> PathBuf {
    for i in 0.. {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("boundary-{}-{i}", std::process::id()));
        match fs::create_dir(&dir) {
            Ok(()) => return dir,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("{e}"),
        }
    }
    unreachable!()
}

#[derive(Debug, Clone, Copy)]
enum Scope {
    Clean,
    Skip(&'static str),
    File(&'static str),
    Module(&'static str),
}

fn check(bytes: &[u8], scope: Scope) {
    let dir = fresh();
    fs::write(dir.join("policy.toml"), POLICY).unwrap();
    fs::write(dir.join("z.ts"), HEALTHY).unwrap();
    fs::write(dir.join("a.ts"), bytes).unwrap();
    let doc = read(&dir).doc;
    let healthy = key("z.ts", "healthy");
    let module = key("a.ts", "<module>");
    let mut coverage = Inventory {
        files: vec!["a.ts".into(), "z.ts".into()],
        skipped_files: vec![],
        excluded_dirs: vec![],
        unmodeled_sinks: vec![],
        unknown_functions: vec![],
    };
    let mut functions = vec![];
    let mut diagnostics = vec![];
    match scope {
        Scope::Clean => {}
        Scope::Skip(reason) => {
            coverage.files = vec!["z.ts".into()];
            coverage.skipped_files.push(Skipped {
                path: "a.ts".into(),
                reason: reason.into(),
            });
        }
        Scope::File(cause) => diagnostics.push(Diagnostic {
            path: "a.ts".into(),
            cause: cause.into(),
            function: None,
            at: None,
        }),
        Scope::Module(status) => {
            functions.push(Function {
                key: module.clone(),
                coverage: status.into(),
            });
            if status == "Unknown" {
                coverage.unknown_functions.push(module.clone());
            }
            if status != "Complete" {
                diagnostics.push(Diagnostic {
                    path: "a.ts".into(),
                    function: Some(module),
                    at: Some("a.ts:1:1".into()),
                    cause: if status == "Partial" {
                        "UnsupportedConstruct"
                    } else {
                        "DepthCap"
                    }
                    .into(),
                });
            }
        }
    }
    functions.push(Function {
        key: healthy.clone(),
        coverage: "Complete".into(),
    });
    assert_eq!(doc.coverage, coverage, "{scope:?}");
    assert_eq!(doc.functions, functions, "{scope:?}");
    assert_eq!(doc.unknowns, diagnostics, "{scope:?}");
    let [task] = doc.obligations.as_slice() else {
        panic!("missing healthy neighbor or extra site")
    };
    let stable = Stable {
        pred: "Allowed".into(),
        action: "update".into(),
        principal_role: "param:0".into(),
        resource_binding: "arg-role:arg:0".into(),
    };
    assert_eq!(task.id, cases::obligation_id(&healthy, "save", &stable));
    assert_eq!(task.stable_requirement, stable);
    assert_eq!(task.slice_root, healthy);
    assert_eq!(
        task.site,
        Sink {
            kind: "sink".into(),
            callee_hint: "save".into(),
            ordinal: 0,
            at: "z.ts:2:30".into()
        }
    );
    assert_eq!(
        task.requirement,
        Need {
            pred: "Allowed".into(),
            principal: Some("u#0".into()),
            action: "update".into(),
            resource: Some("x#0".into()),
            candidates: vec!["x#0".into()]
        }
    );
    assert_eq!(task.state, State::Resolved("StaticCandidate".into()));
    let e = &task.evidence[0];
    assert_eq!(e.class, "StaticCandidate");
    assert_eq!(e.coverage, "None");
    assert_eq!(e.checker, "perm-dataflow/0");
    assert!(
        task.taints.is_empty()
            && e.unknown_causes.is_empty()
            && e.fact_origins.is_empty()
            && e.near_misses.is_empty()
            && e.assumptions.is_empty()
    );
    assert_eq!(
        e.path_witness,
        Some(Witness {
            steps: vec![Step {
                at: "z.ts:2:30".into(),
                note: "no derivation for x#0".into()
            }]
        })
    );
}

#[test]
fn structural_capture_limits_and_invalid_text() {
    use Scope::*;
    check(&[255], Skip("non_utf8"));
    let mut data = vec![b' '; LIMIT];
    check(&data, Clean);
    data[..3].copy_from_slice(b"+0;");
    check(&data, Module("Partial"));
    data[0] = 255;
    check(&data, Skip("non_utf8"));
    data.push(b' ');
    check(&data, Skip("too_large"));
    data[0] = b'+';
    check(&data, Skip("too_large"));
}

#[test]
fn structural_prescan_and_lowering_scopes() {
    use Scope::*;
    for (fill, limit) in [(')', 2049), (';', 1024)] {
        for prefix in ["//", "+0;//"] {
            let mut text = prefix.to_owned();
            text.extend(std::iter::repeat_n(fill, limit - prefix.len()));
            check(
                text.as_bytes(),
                if prefix == "//" {
                    Clean
                } else {
                    Module("Partial")
                },
            );
            text.push(fill);
            check(text.as_bytes(), File("DepthCap"));
        }
    }
    // Word counting is independent of the punctuation and nesting limits.
    let prefix = format!("+0;//{}", "!".repeat(1019));
    check(prefix.as_bytes(), Module("Partial"));
    check(format!("{prefix}!").as_bytes(), File("DepthCap"));
    check(format!("{prefix}x").as_bytes(), Module("Partial"));
    check(format!("{prefix}x y").as_bytes(), File("DepthCap"));
    for (token, n) in [("(", 1024), (")", 2049)] {
        check(token.repeat(n).as_bytes(), File("ParseError"));
        check(token.repeat(n + 1).as_bytes(), File("DepthCap"));
    }
    for (n, status) in [(62, "Complete"), (63, "Unknown"), (1024, "Unknown")] {
        let text = format!("{}0{}", "(".repeat(n), ")".repeat(n));
        check(text.as_bytes(), Module(status));
    }
    for text in ["const = ;", "let a; let a;"] {
        check(text.as_bytes(), File("ParseError"));
    }
}
